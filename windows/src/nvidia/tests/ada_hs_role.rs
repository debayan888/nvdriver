//! Role-policy mocks and an actual reset/HS adapter with scripted transport.
//! No physical device, native Windows kernel or firmware is executed.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{
    ada_hs_role::*,
    falcon_dma::FalconDmaIo,
    falcon_hs::{
        HsError, HsHaltOutcome, HsLaunchPlan, HsLimits, HsPhase, MailboxInputs, MailboxReadback,
    },
    falcon_reset::{
        self, AdaFalcon, CoreSelection, FalconResetIo, ResetBudget, ResetError, ResetPhase,
        ResetReport,
    },
    fwsec::HsUcode,
};
use std::collections::VecDeque;
const B: u32 = falcon_reset::SEC2_BASE;
fn plan(engine: AdaFalcon) -> HsLaunchPlan {
    HsLaunchPlan::new(
        engine,
        &HsUcode {
            image_len: 1024,
            imem_size: 512,
            dmem_base_img: 512,
            dmem_size: 512,
            dmem_sign: 128,
            sig_base_img: 640,
            sig_size: 384,
            sig_count: 1,
            engine_id: 1,
            ..Default::default()
        },
        0x1234_0000,
        1024,
    )
    .unwrap()
}
fn mail(first: u32, second: u32) -> MailboxReadback {
    MailboxReadback {
        first: Some(Ok(first)),
        second: Some(Ok(second)),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Read(u32),
    Reset,
    Execute(MailboxInputs),
}
struct Io {
    reads: VecDeque<(u32, u32)>,
    calls: Vec<Op>,
    failure: Option<usize>,
    after: MailboxReadback,
}
impl Io {
    fn new(reads: &[(u32, u32)]) -> Self {
        Self {
            reads: reads.iter().copied().collect(),
            calls: vec![],
            failure: None,
            after: mail(0, 0x456),
        }
    }
    fn call(&mut self, op: Op) -> Result<(), NvStatus> {
        let at = self.calls.len();
        self.calls.push(op);
        if self.failure == Some(at) {
            Err(NvStatus::TIMEOUT)
        } else {
            Ok(())
        }
    }
}
impl HsRoleIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        self.call(Op::Read(r))?;
        let (expected, v) = self.reads.pop_front().unwrap();
        assert_eq!(r, expected);
        Ok(v)
    }
    fn reset_sec2(&mut self) -> Result<ResetReport, ResetError> {
        self.call(Op::Reset).map_err(|status| ResetError {
            phase: ResetPhase::Scrub,
            status,
        })?;
        Ok(ResetReport {
            pre_reset_ready: true,
            core_selection: CoreSelection::AlreadyFalcon,
        })
    }
    fn execute_hs(&mut self, p: &HsLaunchPlan, m: MailboxInputs) -> Result<HsHaltOutcome, HsError> {
        assert_eq!(p.engine(), AdaFalcon::Sec2);
        self.call(Op::Execute(m)).map_err(|status| HsError {
            phase: HsPhase::Halt,
            status,
            mailboxes: self.after,
        })?;
        Ok(HsHaltOutcome {
            mailboxes: self.after,
        })
    }
}
fn state(gc6: bool) -> UnloadState {
    UnloadState {
        entering_gc6: gc6,
        full_chip_reset: false,
    }
}
#[test]
fn scrubber_threshold_all_fields_requires_post_execution_handoff() {
    let p = plan(AdaFalcon::Sec2);
    for before in 0..8 {
        for after in 0..8 {
            let mut io = Io::new(&[
                (SCRUBBER_SCRATCH, (before << 29) | 0x12345),
                (SCRUBBER_SCRATCH, (after << 29) | 0x12345),
            ]);
            let r = scrubber_if_needed(&mut io, Some(&p));
            if before >= 3 {
                assert_eq!(r, Ok(RoleOutcome::Skipped));
                assert_eq!(io.calls.len(), 1);
            } else {
                assert_eq!(
                    io.calls,
                    vec![
                        Op::Read(SCRUBBER_SCRATCH),
                        Op::Reset,
                        Op::Execute(MailboxInputs::default()),
                        Op::Read(SCRUBBER_SCRATCH)
                    ]
                );
                if after >= 3 {
                    assert!(matches!(r, Ok(RoleOutcome::Executed { .. })));
                } else {
                    let e = r.unwrap_err();
                    assert_eq!((e.phase, e.status), (RolePhase::ScrubberAfter, ROLE_FAILED));
                }
            }
        }
    }
}
#[test]
fn skipped_scrubber_needs_no_image_but_incomplete_scrubber_requires_sec2() {
    let mut io = Io::new(&[(SCRUBBER_SCRATCH, 3 << 29)]);
    assert_eq!(scrubber_if_needed(&mut io, None), Ok(RoleOutcome::Skipped));
    let mut io = Io::new(&[(SCRUBBER_SCRATCH, 0)]);
    assert_eq!(
        scrubber_if_needed(&mut io, None).unwrap_err().status,
        INVALID_STATE
    );
    assert_eq!(io.calls.len(), 1);
    let p = plan(AdaFalcon::Gsp);
    let mut io = Io::new(&[(SCRUBBER_SCRATCH, 0)]);
    assert_eq!(
        scrubber_if_needed(&mut io, Some(&p)).unwrap_err().status,
        NvStatus::NOT_SUPPORTED
    );
    assert_eq!(io.calls.len(), 1);
}
#[test]
fn load_splits_full_address_and_captures_mailboxes_after_reset() {
    let p = plan(AdaFalcon::Sec2);
    for argument in [0, 1, 0x1234_5678_9abc_def0, u64::MAX] {
        let mut io = Io::new(&[(B + 0x40, u32::MAX), (B + 0x44, 0xbadf_0000)]);
        let r = booter_load(&mut io, Some(&p), argument).unwrap();
        assert_eq!(
            io.calls,
            vec![
                Op::Reset,
                Op::Read(B + 0x40),
                Op::Read(B + 0x44),
                Op::Execute(MailboxInputs {
                    first: Some(argument as u32),
                    second: Some((argument >> 32) as u32)
                })
            ]
        );
        assert_eq!(
            r,
            RoleOutcome::Executed {
                before: mail(u32::MAX, 0xbadf_0000),
                after: mail(0, 0x456)
            }
        );
    }
}
#[test]
fn booter_zero_status_required_but_second_mailbox_is_diagnostic() {
    let p = plan(AdaFalcon::Sec2);
    for m0 in [0, 1, 0x1234, u32::MAX] {
        let mut io = Io::new(&[(B + 0x40, 7), (B + 0x44, 9)]);
        io.after = mail(m0, u32::MAX);
        let r = booter_load(&mut io, Some(&p), 0);
        if m0 == 0 {
            assert!(r.is_ok());
        } else {
            let e = r.unwrap_err();
            assert_eq!(
                (e.phase, e.status, e.mailboxes),
                (RolePhase::ResultMailboxes, ROLE_FAILED, io.after)
            );
        }
    }
}
#[test]
fn malformed_successful_hs_provider_cannot_erase_missing_or_failed_readbacks() {
    let p = plan(AdaFalcon::Sec2);
    for after in [
        MailboxReadback::default(),
        MailboxReadback {
            first: Some(Ok(0)),
            second: None,
        },
        MailboxReadback {
            first: Some(Err(NvStatus::INVALID_DATA)),
            second: Some(Ok(0)),
        },
        MailboxReadback {
            first: Some(Ok(0)),
            second: Some(Err(NvStatus::INVALID_DATA)),
        },
    ] {
        let mut io = Io::new(&[(B + 0x40, 0), (B + 0x44, 0)]);
        io.after = after;
        let e = booter_load(&mut io, Some(&p), 0).unwrap_err();
        assert_eq!(
            (e.phase, e.status, e.mailboxes),
            (RolePhase::ResultMailboxes, NvStatus::INVALID_DATA, after)
        );
    }
}
#[test]
fn full_chip_reset_blocks_before_wpr_and_masked_zero_wpr_skips_without_image() {
    let mut io = Io::new(&[]);
    let e = booter_unload_if_needed(
        &mut io,
        None,
        0,
        UnloadState {
            full_chip_reset: true,
            ..state(false)
        },
    )
    .unwrap_err();
    assert_eq!(
        (e.phase, e.status),
        (RolePhase::Precondition, GPU_IN_FULLCHIP_RESET)
    );
    assert!(io.calls.is_empty());
    for low_bits in 0..16 {
        let mut io = Io::new(&[(WPR2_ADDR_HI, low_bits)]);
        assert_eq!(
            booter_unload_if_needed(&mut io, None, 0, state(false)),
            Ok(RoleOutcome::Skipped)
        );
        assert_eq!(io.calls.len(), 1);
    }
}
#[test]
fn unload_gc6_defaults_address_override_and_final_wpr_state() {
    let p = plan(AdaFalcon::Sec2);
    for gc6 in [false, true] {
        for argument in [0, 1, 0x7fff_1234_89ab_cdef, u64::MAX] {
            for after_up in [false, true] {
                let mut io = Io::new(&[
                    (WPR2_ADDR_HI, 0x10),
                    (B + 0x40, 2),
                    (B + 0x44, 3),
                    (WPR2_ADDR_HI, if after_up { 0x10 } else { 0xf }),
                ]);
                let r = booter_unload_if_needed(&mut io, Some(&p), argument, state(gc6));
                let default = if gc6 { 0xdead_dead } else { 0xff };
                let inputs = if argument == 0 {
                    MailboxInputs {
                        first: Some(default),
                        second: Some(default),
                    }
                } else {
                    MailboxInputs {
                        first: Some(argument as u32),
                        second: Some((argument >> 32) as u32),
                    }
                };
                assert_eq!(
                    io.calls,
                    vec![
                        Op::Read(WPR2_ADDR_HI),
                        Op::Reset,
                        Op::Read(B + 0x40),
                        Op::Read(B + 0x44),
                        Op::Execute(inputs),
                        Op::Read(WPR2_ADDR_HI)
                    ]
                );
                if gc6 == after_up {
                    assert!(r.is_ok());
                } else {
                    let e = r.unwrap_err();
                    assert_eq!((e.phase, e.status), (RolePhase::WprAfter, ROLE_FAILED));
                }
            }
        }
    }
}
#[test]
fn required_image_precedes_reset_and_unload_reset_failure_is_terminal() {
    let mut io = Io::new(&[]);
    assert_eq!(
        booter_load(&mut io, None, 0).unwrap_err().status,
        INVALID_STATE
    );
    assert!(io.calls.is_empty());
    let mut io = Io::new(&[(WPR2_ADDR_HI, 0x10)]);
    assert_eq!(
        booter_unload_if_needed(&mut io, None, 0, state(false))
            .unwrap_err()
            .status,
        INVALID_STATE
    );
    assert_eq!(io.calls.len(), 1);
    let p = plan(AdaFalcon::Sec2);
    let mut io = Io::new(&[(WPR2_ADDR_HI, 0x10)]);
    io.failure = Some(1);
    let e = booter_unload_if_needed(&mut io, Some(&p), 0, state(false)).unwrap_err();
    assert_eq!((e.phase, e.status), (RolePhase::Reset, NvStatus::TIMEOUT));
    assert_eq!(e.reset.unwrap().phase, ResetPhase::Scrub);
    assert_eq!(io.calls.len(), 2);
}
fn role(role: usize, io: &mut impl HsRoleIo, p: &HsLaunchPlan) -> Result<RoleOutcome, RoleError> {
    match role {
        0 => scrubber_if_needed(io, Some(p)),
        1 => booter_load(io, Some(p), 0x1234_5678_0000),
        _ => booter_unload_if_needed(io, Some(p), 0, state(false)),
    }
}
fn script(role: usize) -> Vec<(u32, u32)> {
    match role {
        0 => vec![(SCRUBBER_SCRATCH, 0), (SCRUBBER_SCRATCH, 3 << 29)],
        1 => vec![(B + 0x40, 0x12), (B + 0x44, 0x34)],
        _ => vec![
            (WPR2_ADDR_HI, 0x10),
            (B + 0x40, 0x12),
            (B + 0x44, 0x34),
            (WPR2_ADDR_HI, 0),
        ],
    }
}
#[test]
fn all_fourteen_role_boundaries_stop_on_failure_with_phase_and_original_status() {
    let p = plan(AdaFalcon::Sec2);
    let phases = [
        vec![
            RolePhase::ScrubberBefore,
            RolePhase::Reset,
            RolePhase::Hs,
            RolePhase::ScrubberAfter,
        ],
        vec![
            RolePhase::Reset,
            RolePhase::BeforeMailboxes,
            RolePhase::BeforeMailboxes,
            RolePhase::Hs,
        ],
        vec![
            RolePhase::WprBefore,
            RolePhase::Reset,
            RolePhase::BeforeMailboxes,
            RolePhase::BeforeMailboxes,
            RolePhase::Hs,
            RolePhase::WprAfter,
        ],
    ];
    for (which, expected) in phases.iter().enumerate() {
        for (at, phase) in expected.iter().enumerate() {
            let mut io = Io::new(&script(which));
            io.failure = Some(at);
            let e = role(which, &mut io, &p).unwrap_err();
            assert_eq!((e.phase, e.status), (*phase, NvStatus::TIMEOUT));
            assert_eq!(io.calls.len(), at + 1);
            if *phase == RolePhase::Hs {
                assert_eq!(e.hs.unwrap().phase, HsPhase::Halt);
                assert_eq!(e.mailboxes, io.after);
            }
        }
    }
}
#[test]
fn poison_control_words_cannot_become_scrubbed_or_wpr_state() {
    let p = plan(AdaFalcon::Sec2);
    for word in [u32::MAX, 0xbadf_0000, 0xbadf_4321] {
        for which in 0..4 {
            let mut reads = script(if which < 2 { 0 } else { 2 });
            let at = if which == 0 || which == 2 {
                0
            } else {
                reads.len() - 1
            };
            reads[at].1 = word;
            let mut io = Io::new(&reads);
            let e = role(if which < 2 { 0 } else { 2 }, &mut io, &p).unwrap_err();
            assert_eq!(e.status, NvStatus::INVALID_DATA);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Read(u32),
    Write(u32, u32),
    Now,
    Step,
}
struct HardwareScript {
    calls: Vec<Transport>,
    failure: Option<usize>,
    started: bool,
    gc6: bool,
}
impl HardwareScript {
    fn new() -> Self {
        Self {
            calls: vec![],
            failure: None,
            started: false,
            gc6: false,
        }
    }
    fn call(&mut self, op: Transport) -> Result<(), NvStatus> {
        let at = self.calls.len();
        self.calls.push(op);
        if self.failure == Some(at) {
            Err(NvStatus::TIMEOUT)
        } else {
            Ok(())
        }
    }
}
impl FalconDmaIo for HardwareScript {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        self.call(Transport::Read(r))?;
        Ok(match r {
            SCRUBBER_SCRATCH => {
                if self.started {
                    3 << 29
                } else {
                    0
                }
            }
            WPR2_ADDR_HI => {
                if !self.started || self.gc6 {
                    0x10
                } else {
                    0
                }
            }
            r if r == B + falcon_reset::HWCFG2 => falcon_reset::RESET_READY,
            r if r == B + 0x118 => 2,
            r if r == B + 0x100 => {
                if self.started {
                    0x10
                } else {
                    0
                }
            }
            r if [
                B + falcon_reset::ENGINE,
                B + 0x624,
                B + 0x600,
                B + 0x40,
                B + 0x44,
            ]
            .contains(&r) =>
            {
                0
            }
            _ => panic!("unexpected read {r:x}"),
        })
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        self.call(Transport::Write(r, v))?;
        if r == B + 0x100 || r == B + 0x130 {
            self.started = true;
        }
        Ok(())
    }
}
impl FalconResetIo for HardwareScript {
    fn now_us(&mut self) -> Result<u64, NvStatus> {
        self.call(Transport::Now)?;
        Ok(0)
    }
    fn poll_step(&mut self) -> Result<(), NvStatus> {
        self.call(Transport::Step)
    }
}
fn core_role(
    which: usize,
    io: &mut HardwareScript,
    p: &HsLaunchPlan,
) -> Result<RoleOutcome, RoleError> {
    let mut actual = CoreRoleIo::new(
        io,
        0x194,
        ResetBudget::new(100, 4).unwrap(),
        HsLimits::new(4, 100, 4).unwrap(),
    );
    role(which, &mut actual, p)
}
#[test]
fn core_adapter_runs_actual_reset_dma_pkc_cpu_halt_and_role_postcheck() {
    let p = plan(AdaFalcon::Sec2);
    for which in 0..3 {
        let mut io = HardwareScript::new();
        assert!(matches!(
            core_role(which, &mut io, &p),
            Ok(RoleOutcome::Executed { .. })
        ));
        let writes: Vec<_> = io
            .calls
            .iter()
            .filter_map(|c| {
                if let Transport::Write(r, v) = c {
                    Some((*r, *v))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            &writes[..3],
            &[(B + 0x3c0, 1), (B + 0x3c0, 0), (B + 0x84, 0x194)]
        );
        assert!(writes.contains(&(B + 0x1210, 128)));
        assert!(writes.contains(&(B + 0x100, 2)));
        assert_eq!(
            io.calls.last(),
            Some(&Transport::Read(match which {
                0 => SCRUBBER_SCRATCH,
                1 => B + 0x44,
                _ => WPR2_ADDR_HI,
            }))
        );
    }
}
#[test]
fn core_adapter_stops_at_every_actual_transport_failure() {
    let p = plan(AdaFalcon::Sec2);
    let mut total = 0;
    for which in 0..3 {
        let mut baseline = HardwareScript::new();
        core_role(which, &mut baseline, &p).unwrap();
        for at in 0..baseline.calls.len() {
            let mut io = HardwareScript::new();
            io.failure = Some(at);
            let error = core_role(which, &mut io, &p).unwrap_err();
            assert_eq!(error.status, NvStatus::TIMEOUT);
            assert_eq!(io.calls, baseline.calls[..=at]);
            total += 1;
        }
    }
    eprintln!("Actual-core role adapter transport cutpoints: {total}");
}

#[test]
fn direct_adapter_and_wrapper_reject_wrong_engine_or_ambiguous_mask_before_io() {
    for (engine, mask) in [
        (AdaFalcon::Gsp, 1),
        (AdaFalcon::Sec2, 0x401),
        (AdaFalcon::Sec2, 0x400),
    ] {
        let p = HsLaunchPlan::new(
            engine,
            &HsUcode {
                image_len: 1024,
                imem_size: 512,
                dmem_base_img: 512,
                dmem_size: 512,
                dmem_sign: 128,
                sig_base_img: 640,
                sig_size: 384,
                sig_count: 1,
                engine_id: mask,
                ..Default::default()
            },
            0x1234_0000,
            1024,
        )
        .unwrap();
        let mut io = HardwareScript::new();
        let mut adapter = CoreRoleIo::new(
            &mut io,
            0x194,
            ResetBudget::new(100, 4).unwrap(),
            HsLimits::new(4, 100, 4).unwrap(),
        );
        assert_eq!(
            adapter
                .execute_hs(&p, MailboxInputs::default())
                .unwrap_err()
                .status,
            NvStatus::NOT_SUPPORTED
        );
        assert_eq!(
            booter_load(&mut adapter, Some(&p), 0).unwrap_err().status,
            NvStatus::NOT_SUPPORTED
        );
        assert!(io.calls.is_empty());
    }
}
