// Ordinary host RAM and mocked QPC/stall only. No device or driver is opened.
use falcon_io::{scaled_microseconds, NativeFalconIo};
use nv_win_abi::{wddm::PciResourceBar, NvStatus};
use nv_win_core::gpu::{
    falcon_dma::FalconDmaIo,
    falcon_reset::{self, AdaFalcon, FalconResetIo},
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
#[derive(Default)]
struct ClockState {
    frequency: i64,
    current: i64,
    increment: i64,
    responses: VecDeque<i64>,
    queries: usize,
    stalls: Vec<u32>,
}
static CLOCK: Mutex<ClockState> = Mutex::new(ClockState {
    frequency: 1_000_000,
    current: 0,
    increment: 1,
    responses: VecDeque::new(),
    queries: 0,
    stalls: Vec::new(),
});
fn clock(f: impl FnOnce(&mut ClockState)) {
    f(&mut CLOCK.lock().unwrap());
}
struct Memory {
    words: Vec<u32>,
    mapping: pci::MappedBar0,
}
impl Memory {
    fn new() -> Self {
        clock(|c| {
            *c = ClockState {
                frequency: 1_000_000,
                increment: 1,
                ..Default::default()
            }
        });
        let mut words = vec![0u32; 0x0100_0000 / 4 + 2];
        nt::MEMORY.store(
            unsafe { words.as_mut_ptr().add(1).cast() },
            Ordering::SeqCst,
        );
        let mapping = unsafe {
            pci::MappedBar0::map(PciResourceBar {
                physical_address: 0x1000_0000,
                size: 0x0100_0000,
                ..Default::default()
            })
        }
        .unwrap();
        Self { words, mapping }
    }
    fn get(&self, r: u32) -> u32 {
        self.words[1 + r as usize / 4]
    }
    fn set(&mut self, r: u32, v: u32) {
        self.words[1 + r as usize / 4] = v;
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe { self.mapping.unmap() };
    }
}

#[test]
fn attachment_validates_mapping_budget_cancel_and_frequency_before_access() {
    let mut memory = Memory::new();
    let cancelled = AtomicBool::new(false);
    for (timeout, ops) in [(0, 1), (1, 0)] {
        assert!(matches!(
            unsafe {
                NativeFalconIo::attach(
                    &mut memory.mapping,
                    &cancelled,
                    AdaFalcon::Sec2,
                    timeout,
                    ops,
                )
            },
            Err(NvStatus::INVALID_ARGUMENT)
        ));
    }
    let mut absent = pci::MappedBar0::unmapped();
    assert!(
        unsafe { NativeFalconIo::attach(&mut absent, &cancelled, AdaFalcon::Gsp, 100, 10) }
            .is_err()
    );
    cancelled.store(true, Ordering::Release);
    assert!(matches!(
        unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Sec2, 100, 10)
        },
        Err(NvStatus::STATE_IN_USE)
    ));
    clock(|c| assert_eq!(c.queries, 0));
    cancelled.store(false, Ordering::Release);
    for frequency in [0, -1] {
        clock(|c| c.frequency = frequency);
        assert!(matches!(
            unsafe {
                NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Sec2, 100, 10)
            },
            Err(NvStatus::INVALID_DATA)
        ));
    }
    clock(|c| {
        c.frequency = 1_000_000;
        c.responses = VecDeque::from([-1]);
    });
    assert!(matches!(
        unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Sec2, 100, 10)
        },
        Err(NvStatus::INVALID_DATA)
    ));
    assert!(memory.words.iter().all(|v| *v == 0));
}
#[test]
fn allowlist_and_latched_cancellation_exclude_other_engine_and_unsafe_controls() {
    let mut memory = Memory::new();
    let cancelled = AtomicBool::new(false);
    let b = AdaFalcon::Sec2.primary();
    memory.set(b + falcon_reset::HWCFG2, 2);
    {
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Sec2, 1000, 100)
        }
        .unwrap();
        assert_eq!(io.read32(b + falcon_reset::HWCFG2), Ok(2));
        assert_eq!(io.write32(b + falcon_reset::ENGINE, 1), Ok(()));
        let before = CLOCK.lock().unwrap().queries;
        for r in [
            0,
            b + 0x104,
            b + 0xf5,
            AdaFalcon::Gsp.primary() + 0x3c0,
            0x137300,
            u32::MAX,
        ] {
            assert_eq!(io.read32(r), Err(NvStatus::INVALID_ARGUMENT));
            assert_eq!(io.write32(r, 99), Err(NvStatus::INVALID_ARGUMENT));
        }
        clock(|c| assert_eq!(c.queries, before));
        cancelled.store(true, Ordering::Release);
        assert_eq!(
            io.write32(b + falcon_reset::ENGINE, 0),
            Err(NvStatus::STATE_IN_USE)
        );
        cancelled.store(false, Ordering::Release);
        assert_eq!(
            io.write32(b + falcon_reset::ENGINE, 0),
            Err(NvStatus::STATE_IN_USE)
        );
        clock(|c| assert_eq!(c.queries, before));
    }
    assert_eq!(memory.get(b + falcon_reset::ENGINE), 1);
    assert_eq!(memory.get(b + 0x104), 0);
    assert_eq!(memory.words.first(), Some(&0));
    assert_eq!(memory.words.last(), Some(&0));
}
#[test]
fn poison_read_is_fatal_before_reset_and_checked_mapping_rejects_bad_offsets() {
    let mut memory = Memory::new();
    let cancelled = AtomicBool::new(false);
    let b = AdaFalcon::Gsp.primary();
    for value in [u32::MAX, 0xbadf0000, 0xbadf0010] {
        memory.set(b + falcon_reset::HWCFG2, value);
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Gsp, 1000, 100)
        }
        .unwrap();
        assert_eq!(
            falcon_reset::reset(
                &mut io,
                AdaFalcon::Gsp,
                0x197000a1,
                falcon_reset::ResetBudget::new(100, 3).unwrap()
            ),
            Err(falcon_reset::ResetError {
                phase: falcon_reset::ResetPhase::PreReset,
                status: NvStatus::INVALID_DATA
            })
        );
    }
    assert_eq!(memory.get(b + falcon_reset::ENGINE), 0);
    for r in [1, 0x0100_0000, u32::MAX] {
        assert_eq!(
            memory.mapping.read32_checked(r),
            Err(NvStatus::INVALID_ARGUMENT)
        );
        assert_eq!(
            memory.mapping.write32_checked(r, 1),
            Err(NvStatus::INVALID_ARGUMENT)
        );
    }
    unsafe { memory.mapping.unmap() };
    assert_eq!(
        memory.mapping.read32_checked(0),
        Err(NvStatus::INVALID_ARGUMENT)
    );
}
#[test]
fn clock_regression_session_limits_and_one_microsecond_stall_stop_processing() {
    let mut memory = Memory::new();
    let cancelled = AtomicBool::new(false);
    clock(|c| c.responses = VecDeque::from([100, 99]));
    {
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Gsp, 100, 10)
        }
        .unwrap();
        assert_eq!(io.now_us(), Err(NvStatus::INVALID_DATA));
    }
    clock(|c| {
        c.current = 0;
        c.increment = 1;
    });
    {
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Gsp, 3, 10)
        }
        .unwrap();
        assert_eq!(io.now_us(), Ok(1));
        assert_eq!(io.poll_step(), Err(NvStatus::TIMEOUT));
    }
    clock(|c| {
        assert_eq!(c.stalls, vec![1]);
        c.current = 0;
        c.increment = 0;
    });
    {
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Gsp, 100, 2)
        }
        .unwrap();
        assert_eq!(io.now_us(), Ok(0));
        assert_eq!(io.now_us(), Ok(0));
        let q = CLOCK.lock().unwrap().queries;
        assert_eq!(io.now_us(), Err(NvStatus::TIMEOUT));
        clock(|c| assert_eq!(c.queries, q));
    }
    clock(|c| {
        c.frequency = 1_000_000;
        c.responses = VecDeque::from([i64::MAX - 1, i64::MAX]);
    });
    {
        let mut io = unsafe {
            NativeFalconIo::attach(&mut memory.mapping, &cancelled, AdaFalcon::Gsp, 100, 2)
        }
        .unwrap();
        assert_eq!(io.now_us(), Ok(1));
    }
}
#[test]
fn integer_time_scaling_matches_wide_reference_at_extremes_and_random_inputs() {
    assert_eq!(scaled_microseconds(1, 0), None);
    assert_eq!(scaled_microseconds(1, u64::MAX), None);
    let check = |ticks: u64, freq: u64| {
        let wide = u128::from(ticks) * 1_000_000 / u128::from(freq);
        let expected = u64::try_from(wide).ok();
        assert_eq!(
            scaled_microseconds(ticks, freq),
            expected,
            "ticks={ticks} frequency={freq}"
        );
    };
    for freq in [1, 3, 1_000_000, 10_000_000, i64::MAX as u64] {
        for ticks in [0, 1, freq - 1, freq, u64::MAX - 1, u64::MAX] {
            check(ticks, freq);
        }
    }
    let mut seed = 0x4050_ada5_1970_0001u64;
    for _ in 0..100_000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let ticks = seed;
        seed = seed.rotate_left(29) ^ 0xf00d_cafe_9191_2323;
        let freq = (seed & i64::MAX as u64).max(1);
        check(ticks, freq);
    }
}
