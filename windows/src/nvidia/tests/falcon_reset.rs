//! Synthetic register/time scripts only: no mapping, device or firmware access.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{falcon_dma::FalconDmaIo, falcon_reset::*};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Read(u32),
    Write(u32, u32),
    Now,
    Step,
}
struct Io {
    reads: VecDeque<(u32, u32)>,
    times: VecDeque<u64>,
    tick: u64,
    delta: u64,
    calls: Vec<Call>,
    fail_at: Option<usize>,
    error: NvStatus,
}
impl Io {
    fn new(reads: Vec<(u32, u32)>) -> Self {
        Self {
            reads: reads.into(),
            times: VecDeque::new(),
            tick: 0,
            delta: 1,
            calls: Vec::new(),
            fail_at: None,
            error: NvStatus::INVALID_DATA,
        }
    }
    fn call(&mut self, call: Call) -> Result<(), NvStatus> {
        let index = self.calls.len();
        self.calls.push(call);
        if self.fail_at == Some(index) {
            Err(self.error)
        } else {
            Ok(())
        }
    }
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        self.call(Call::Read(r))?;
        let (expected, v) = self.reads.pop_front().expect("unexpected read");
        assert_eq!(r, expected);
        Ok(v)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        self.call(Call::Write(r, v))
    }
}
impl FalconResetIo for Io {
    fn now_us(&mut self) -> Result<u64, NvStatus> {
        self.call(Call::Now)?;
        if let Some(v) = self.times.pop_front() {
            Ok(v)
        } else {
            let v = self.tick;
            self.tick += self.delta;
            Ok(v)
        }
    }
    fn poll_step(&mut self) -> Result<(), NvStatus> {
        self.call(Call::Step)
    }
}
const CHIP: u32 = 0x1970_00a1;
fn limits() -> ResetBudget {
    ResetBudget::new(1000, 3).unwrap()
}
fn edges(reads: &mut Vec<(u32, u32)>, b: u32) {
    for _ in 0..2 {
        reads.push((b + ENGINE, 0xa5a5_0000));
        for _ in 0..10 {
            reads.push((b + ENGINE, 0xdead_beef));
        }
    }
}
fn successful(engine: AdaFalcon, selection: CoreSelection) -> Io {
    let b = engine.primary();
    let r = engine.secondary();
    let mut reads = vec![(b + HWCFG2, RESET_READY)];
    edges(&mut reads, b);
    reads.push((b + HWCFG2, 0));
    reads.push((
        b + HWCFG2,
        if selection == CoreSelection::Unavailable {
            0
        } else {
            RISCV_ENABLED
        },
    ));
    if selection != CoreSelection::Unavailable {
        reads.push((
            r + BCR_CTRL,
            if selection == CoreSelection::Switched {
                CORE_RISCV
            } else {
                0
            },
        ));
    }
    if selection == CoreSelection::Switched {
        reads.push((r + BCR_CTRL, CORE_VALID));
    }
    Io::new(reads)
}
#[test]
fn exact_engine_edges_propagation_core_switch_and_chip_tag_for_both_engines() {
    for engine in [AdaFalcon::Gsp, AdaFalcon::Sec2] {
        let mut io = successful(engine, CoreSelection::Switched);
        assert_eq!(
            reset(&mut io, engine, CHIP, limits()).unwrap(),
            ResetReport {
                pre_reset_ready: true,
                core_selection: CoreSelection::Switched
            }
        );
        let b = engine.primary();
        let r = engine.secondary();
        let mut expected = vec![Call::Now, Call::Read(b + HWCFG2)];
        for value in [0xa5a5_0001, 0xa5a5_0000] {
            expected.push(Call::Read(b + ENGINE));
            expected.push(Call::Write(b + ENGINE, value));
            expected.extend([Call::Read(b + ENGINE); 10]);
        }
        expected.extend([
            Call::Now,
            Call::Read(b + HWCFG2),
            Call::Read(b + HWCFG2),
            Call::Read(r + BCR_CTRL),
            Call::Write(r + BCR_CTRL, 0),
            Call::Now,
            Call::Read(r + BCR_CTRL),
            Call::Write(b + RM, CHIP),
        ]);
        assert_eq!(io.calls, expected);
        assert!(io.reads.is_empty());
    }
}
#[test]
fn unavailable_or_already_falcon_core_has_no_switch_write() {
    for state in [CoreSelection::Unavailable, CoreSelection::AlreadyFalcon] {
        let mut io = successful(AdaFalcon::Sec2, state);
        assert_eq!(
            reset(&mut io, AdaFalcon::Sec2, CHIP, limits())
                .unwrap()
                .core_selection,
            state
        );
        assert!(!io
            .calls
            .iter()
            .any(|c| matches!(c,Call::Write(r,_) if *r==AdaFalcon::Sec2.secondary()+BCR_CTRL)));
        assert!(io.reads.is_empty());
    }
}
#[test]
fn published_pre_reset_deadline_continues_but_reports_not_ready() {
    let mut io = successful(AdaFalcon::Gsp, CoreSelection::Unavailable);
    io.reads.front_mut().unwrap().1 = 0;
    io.times.extend([0, 150, 200]);
    let result = reset(&mut io, AdaFalcon::Gsp, CHIP, limits()).unwrap();
    assert!(!result.pre_reset_ready);
    assert_eq!(io.calls.last(), Some(&Call::Write(GSP_BASE + RM, CHIP)));
}
#[test]
fn stalled_or_backwards_clock_cannot_bypass_pre_reset_wait() {
    for backwards in [false, true] {
        let mut io = Io::new(vec![(GSP_BASE + HWCFG2, 0); 3]);
        io.delta = 0;
        if backwards {
            io.times.extend([100, 99]);
        }
        let error = reset(&mut io, AdaFalcon::Gsp, CHIP, limits()).unwrap_err();
        assert_eq!(
            error,
            ResetError {
                phase: ResetPhase::PreReset,
                status: if backwards {
                    NvStatus::INVALID_DATA
                } else {
                    NvStatus::TIMEOUT
                }
            }
        );
        assert!(!io.calls.iter().any(|c| matches!(c, Call::Write(..))));
    }
}
#[test]
fn genuine_pre_reset_read_timeout_is_not_treated_as_workaround() {
    let mut io = successful(AdaFalcon::Gsp, CoreSelection::Unavailable);
    io.fail_at = Some(1);
    io.error = NvStatus::TIMEOUT;
    assert_eq!(
        reset(&mut io, AdaFalcon::Gsp, CHIP, limits()),
        Err(ResetError {
            phase: ResetPhase::PreReset,
            status: NvStatus::TIMEOUT
        })
    );
    assert_eq!(io.calls.len(), 2);
}
#[test]
fn scrub_timeout_prevents_core_access_and_rm_programming() {
    for deadline in [false, true] {
        let mut reads = vec![(GSP_BASE + HWCFG2, RESET_READY)];
        edges(&mut reads, GSP_BASE);
        reads.extend([(GSP_BASE + HWCFG2, MEM_SCRUBBING); 3]);
        let mut io = Io::new(reads);
        if deadline {
            io.times.extend([0, 10, 1010]);
        }
        assert_eq!(
            reset(&mut io, AdaFalcon::Gsp, CHIP, limits()),
            Err(ResetError {
                phase: ResetPhase::Scrub,
                status: NvStatus::TIMEOUT
            })
        );
        assert!(!io.calls.contains(&Call::Write(GSP_BASE + RM, CHIP)));
        assert!(!io
            .calls
            .contains(&Call::Read(AdaFalcon::Gsp.secondary() + BCR_CTRL)));
    }
}
#[test]
fn core_switch_timeout_stops_before_rm_tag() {
    let mut io = successful(AdaFalcon::Gsp, CoreSelection::Switched);
    io.reads.pop_back();
    io.reads
        .extend([(AdaFalcon::Gsp.secondary() + BCR_CTRL, 0); 3]);
    assert_eq!(
        reset(&mut io, AdaFalcon::Gsp, CHIP, limits()),
        Err(ResetError {
            phase: ResetPhase::CoreSelect,
            status: NvStatus::TIMEOUT
        })
    );
    assert!(!io.calls.contains(&Call::Write(GSP_BASE + RM, CHIP)));
}
#[test]
fn every_boundary_failure_stops_and_reports_the_exact_phase() {
    for at in 0..34 {
        let mut io = successful(AdaFalcon::Sec2, CoreSelection::Switched);
        io.fail_at = Some(at);
        let phase = match at {
            0..2 => ResetPhase::PreReset,
            2..14 => ResetPhase::AssertReset,
            14..26 => ResetPhase::DeassertReset,
            26..28 => ResetPhase::Scrub,
            28..33 => ResetPhase::CoreSelect,
            _ => ResetPhase::ProgramRm,
        };
        assert_eq!(
            reset(&mut io, AdaFalcon::Sec2, CHIP, limits()),
            Err(ResetError {
                phase,
                status: NvStatus::INVALID_DATA
            }),
            "operation {at}"
        );
        assert_eq!(io.calls.len(), at + 1);
    }
}
#[test]
fn invalid_budgets_are_rejected_and_wait_steps_are_exercised() {
    assert!(ResetBudget::new(0, 1).is_err());
    assert!(ResetBudget::new(1, 0).is_err());
    let mut io = successful(AdaFalcon::Gsp, CoreSelection::Unavailable);
    io.reads.push_front((GSP_BASE + HWCFG2, 0));
    io.reads.push_front((GSP_BASE + HWCFG2, 0));
    assert!(
        reset(&mut io, AdaFalcon::Gsp, CHIP, limits())
            .unwrap()
            .pre_reset_ready
    );
    assert_eq!(io.calls.iter().filter(|c| **c == Call::Step).count(), 2);
    let mut io = successful(AdaFalcon::Gsp, CoreSelection::Unavailable);
    io.reads.push_front((GSP_BASE + HWCFG2, 0));
    io.fail_at = Some(3);
    assert_eq!(
        reset(&mut io, AdaFalcon::Gsp, CHIP, limits()),
        Err(ResetError {
            phase: ResetPhase::PreReset,
            status: NvStatus::INVALID_DATA
        })
    );
    assert_eq!(io.calls.len(), 4);
}

#[test]
fn blocked_and_all_ones_bcr_reads_never_become_successful_core_selection() {
    let register = AdaFalcon::Gsp.secondary() + BCR_CTRL;
    for value in [0xbadf_0000, 0xbadf_0010, u32::MAX] {
        for after_write in [false, true] {
            let mut io = successful(AdaFalcon::Gsp, CoreSelection::Switched);
            let index = if after_write {
                io.reads.iter().rposition(|(r, _)| *r == register)
            } else {
                io.reads.iter().position(|(r, _)| *r == register)
            }
            .unwrap();
            io.reads[index].1 = value;
            assert_eq!(
                reset(&mut io, AdaFalcon::Gsp, CHIP, limits()),
                Err(ResetError {
                    phase: ResetPhase::CoreSelect,
                    status: NvStatus::INVALID_DATA
                })
            );
            assert!(!io.calls.contains(&Call::Write(GSP_BASE + RM, CHIP)));
            assert_eq!(io.calls.contains(&Call::Write(register, 0)), after_write);
        }
    }
}
