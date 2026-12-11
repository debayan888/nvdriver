//! Synthetic HS bytes/register/time scripts only; no firmware or device access.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{
    falcon_dma::FalconDmaIo,
    falcon_hs::*,
    falcon_reset::{AdaFalcon, FalconResetIo},
    fwsec::HsUcode,
};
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
    calls: Vec<Call>,
    times: VecDeque<u64>,
    tick: u64,
    increment: u64,
    fail: Option<usize>,
    error: NvStatus,
}
impl Io {
    fn call(&mut self, c: Call) -> Result<(), NvStatus> {
        let n = self.calls.len();
        self.calls.push(c);
        if self.fail == Some(n) {
            Err(self.error)
        } else {
            Ok(())
        }
    }
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        self.call(Call::Read(r))?;
        let (expected, value) = self.reads.pop_front().expect("unexpected read");
        assert_eq!(r, expected);
        Ok(value)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        self.call(Call::Write(r, v))
    }
}
impl FalconResetIo for Io {
    fn now_us(&mut self) -> Result<u64, NvStatus> {
        self.call(Call::Now)?;
        if let Some(t) = self.times.pop_front() {
            Ok(t)
        } else {
            let t = self.tick;
            self.tick += self.increment;
            Ok(t)
        }
    }
    fn poll_step(&mut self) -> Result<(), NvStatus> {
        self.call(Call::Step)
    }
}
fn ucode() -> HsUcode {
    HsUcode {
        image_len: 1024,
        imem_size: 512,
        dmem_base_img: 512,
        dmem_size: 512,
        dmem_sign: 128,
        engine_id: 1,
        ucode_id: 0x123,
        sig_count: 1,
        sig_size: 384,
        sig_base_img: 640,
        ..Default::default()
    }
}
fn plan(engine: AdaFalcon) -> HsLaunchPlan {
    HsLaunchPlan::new(engine, &ucode(), 0x1234_0000, 1024).unwrap()
}
fn inputs() -> MailboxInputs {
    MailboxInputs {
        first: Some(0x12),
        second: Some(0x34),
    }
}
fn limits() -> HsLimits {
    HsLimits::new(4, 100, 64).unwrap()
}
fn script(engine: AdaFalcon, mail: MailboxInputs, alias: bool, halt_reads: &[u32]) -> Io {
    let b = engine.primary();
    let mut reads = vec![
        (b + FBIF_OFFSET + FBIF_CTL, 0x100),
        (b + FBIF_OFFSET, 0x10003),
    ];
    for _ in 0..2 {
        for value in [0, 0, 0, 2] {
            reads.push((b + 0x118, value));
        }
    }
    reads.push((b + CPUCTL, if alias { CPU_ALIAS_ENABLED } else { 0 }));
    for v in halt_reads {
        reads.push((b + CPUCTL, *v));
    }
    if mail.first.is_some() {
        reads.push((b + MAILBOX0, 0xcafe));
    }
    if mail.second.is_some() {
        reads.push((b + MAILBOX1, 0xbeef));
    }
    Io {
        reads: reads.into(),
        calls: Vec::new(),
        times: VecDeque::new(),
        tick: 0,
        increment: 50,
        fail: None,
        error: NvStatus::INVALID_DATA,
    }
}
fn run(
    p: &HsLaunchPlan,
    io: &mut Io,
    mail: MailboxInputs,
    limits: HsLimits,
) -> Result<HsHaltOutcome, HsError> {
    p.stage(io, mail, limits)?.start_and_wait()
}
fn started(io: &Io, b: u32) -> bool {
    io.calls
        .iter()
        .any(|c| matches!(c,Call::Write(r,_) if *r==b+CPUCTL || *r==b+CPUCTL_ALIAS))
}
#[test]
fn exact_context_dma_pkc_and_boot_vector_precede_optional_mailboxes_and_alias_start() {
    let engine = AdaFalcon::Sec2;
    let b = engine.primary();
    let r = engine.secondary();
    let p = plan(engine);
    let mut io = script(engine, inputs(), true, &[CPU_HALTED]);
    let result = run(&p, &mut io, inputs(), limits()).unwrap();
    assert_eq!(
        result.mailboxes,
        MailboxReadback {
            first: Some(Ok(0xcafe)),
            second: Some(Ok(0xbeef))
        }
    );
    assert_eq!(
        &io.calls[..5],
        &[
            Call::Read(b + 0x624),
            Call::Write(b + 0x624, 0x180),
            Call::Write(b + 0x10c, 0),
            Call::Read(b + 0x600),
            Call::Write(b + 0x600, 0x10005)
        ]
    );
    assert_eq!(
        &io.calls[29..],
        &[
            Call::Write(r + 0x210, 128),
            Call::Write(r + 0x19c, 1),
            Call::Write(r + 0x198, 0x23),
            Call::Write(r + 0x180, 1),
            Call::Write(b + 0x104, 0),
            Call::Write(b + 0x40, 0x12),
            Call::Write(b + 0x44, 0x34),
            Call::Read(b + 0x100),
            Call::Write(b + 0x130, 2),
            Call::Now,
            Call::Read(b + 0x100),
            Call::Read(b + 0x40),
            Call::Read(b + 0x44)
        ]
    );
    assert!(io.reads.is_empty());
}
#[test]
fn stage_only_token_can_be_discarded_without_start_and_cannot_be_reused() {
    let p = plan(AdaFalcon::Gsp);
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[CPU_HALTED]);
    drop(p.stage(&mut io, inputs(), limits()).unwrap());
    assert!(!started(&io, AdaFalcon::Gsp.primary()));
    assert_eq!(io.calls.len(), 36);
}
#[test]
fn both_engines_cpu_alias_modes_and_optional_mailbox_combinations() {
    for engine in [AdaFalcon::Gsp, AdaFalcon::Sec2] {
        for alias in [false, true] {
            for flags in 0..4 {
                let mail = MailboxInputs {
                    first: (flags & 1 != 0).then_some(0),
                    second: (flags & 2 != 0).then_some(0x999),
                };
                let p = plan(engine);
                let mut io = script(engine, mail, alias, &[CPU_HALTED]);
                let result = run(&p, &mut io, mail, limits()).unwrap();
                assert_eq!(result.mailboxes.first, mail.first.map(|_| Ok(0xcafe)));
                assert_eq!(result.mailboxes.second, mail.second.map(|_| Ok(0xbeef)));
                assert!(io.calls.contains(&Call::Write(
                    engine.primary() + if alias { CPUCTL_ALIAS } else { CPUCTL },
                    2
                )));
                assert!(io.reads.is_empty());
            }
        }
    }
}
#[test]
fn all_forty_two_boundary_faults_stop_at_the_exact_phase() {
    for at in 0..42 {
        let p = plan(AdaFalcon::Gsp);
        let mut io = script(AdaFalcon::Gsp, inputs(), false, &[CPU_HALTED]);
        io.fail = Some(at);
        let error = run(&p, &mut io, inputs(), limits()).unwrap_err();
        let phase = match at {
            0..3 => HsPhase::Context,
            3..5 => HsPhase::TransferConfig,
            5..17 => HsPhase::InstructionDma,
            17..29 => HsPhase::DataDma,
            29..33 => HsPhase::Pkc,
            33 => HsPhase::BootVector,
            34..36 => HsPhase::Mailboxes,
            36..38 => HsPhase::Start,
            38..40 => HsPhase::Halt,
            _ => HsPhase::Readback,
        };
        assert_eq!(
            (error.phase, error.status),
            (phase, NvStatus::INVALID_DATA),
            "operation {at}"
        );
        assert_eq!(io.calls.len(), at + 1);
        if at < 36 {
            assert!(!started(&io, AdaFalcon::Gsp.primary()));
        }
    }
}
#[test]
fn queue_timeout_stops_before_pkc_boot_vector_or_cpu_start() {
    let p = plan(AdaFalcon::Gsp);
    let b = AdaFalcon::Gsp.primary();
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[CPU_HALTED]);
    io.reads.truncate(2);
    io.reads.extend([(b + 0x118, 1); 4]);
    let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
    assert_eq!(
        (e.phase, e.status),
        (HsPhase::InstructionDma, NvStatus::TIMEOUT)
    );
    assert!(!started(&io, b));
    assert_eq!(io.calls.len(), 9);
}
#[test]
fn local_halt_timeout_captures_requested_mailboxes_without_claiming_success() {
    let p = plan(AdaFalcon::Gsp);
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[0, 0]);
    let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
    assert_eq!((e.phase, e.status), (HsPhase::Halt, NvStatus::TIMEOUT));
    assert_eq!(
        e.mailboxes,
        MailboxReadback {
            first: Some(Ok(0xcafe)),
            second: Some(Ok(0xbeef))
        }
    );
    assert!(io.reads.is_empty());
}
#[test]
fn diagnostic_read_failure_preserves_original_timeout_and_stops_second_read() {
    let p = plan(AdaFalcon::Gsp);
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[0, 0]);
    io.fail = Some(44);
    let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
    assert_eq!((e.phase, e.status), (HsPhase::Halt, NvStatus::TIMEOUT));
    assert_eq!(
        e.mailboxes,
        MailboxReadback {
            first: Some(Err(NvStatus::INVALID_DATA)),
            second: None
        }
    );
    assert_eq!(io.calls.len(), 45);
}
#[test]
fn clock_transport_timeout_or_regression_does_not_attempt_diagnostic_reads() {
    let p = plan(AdaFalcon::Gsp);
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[0]);
    io.fail = Some(38);
    io.error = NvStatus::TIMEOUT;
    let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
    assert_eq!((e.phase, e.status), (HsPhase::Halt, NvStatus::TIMEOUT));
    assert_eq!(e.mailboxes, MailboxReadback::default());
    assert_eq!(io.calls.len(), 39);
    let mut io = script(AdaFalcon::Gsp, inputs(), false, &[0]);
    io.times.extend([100, 99]);
    let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
    assert_eq!((e.phase, e.status), (HsPhase::Halt, NvStatus::INVALID_DATA));
    assert_eq!(e.mailboxes, MailboxReadback::default());
}
#[test]
fn invalid_signature_geometry_and_limits_fail_before_io() {
    for field in 0..3 {
        let mut u = ucode();
        match field {
            0 => u.sig_base_img += 1,
            1 => {
                u.dmem_sign = 256;
                u.sig_base_img = 768;
                u.image_len = 1280;
            }
            2 => u.boot_addr = 1,
            _ => unreachable!(),
        }
        assert!(HsLaunchPlan::new(AdaFalcon::Gsp, &u, 0x12340000, u.image_len as usize).is_err());
    }
    for v in [(0, 1, 1), (1, 0, 1), (1, 1, 0)] {
        assert!(HsLimits::new(v.0, v.1, v.2).is_err());
    }
}
#[test]
fn poisoned_control_reads_do_not_become_stage_or_halt_success() {
    for poison in [u32::MAX, 0xbadf0000, 0xbadf0010] {
        for nth in [0, 1, 10, 11] {
            let p = plan(AdaFalcon::Gsp);
            let mut io = script(AdaFalcon::Gsp, inputs(), false, &[CPU_HALTED]);
            io.reads[nth].1 = poison;
            let e = run(&p, &mut io, inputs(), limits()).unwrap_err();
            assert_eq!(e.status, NvStatus::INVALID_DATA);
            assert_eq!(
                e.phase,
                match nth {
                    0 => HsPhase::Context,
                    1 => HsPhase::TransferConfig,
                    10 => HsPhase::Start,
                    _ => HsPhase::Halt,
                }
            );
        }
    }
}
