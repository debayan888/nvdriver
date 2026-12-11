//! Restricted native boundary for Ada Falcon reset/DMA. Not used by startup.
//! WDK 10.0.26100 AMD64 register barriers and documented QPC/stall contracts.
use crate::{
    nt::{KeQueryPerformanceCounter, KeStallExecutionProcessor},
    pci::MappedBar0,
};
use core::sync::atomic::{AtomicBool, Ordering};
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{
    falcon_dma::{self, FalconDmaIo},
    falcon_reset::{self, AdaFalcon, FalconResetIo},
};

struct Clock {
    frequency: u64,
    origin: u64,
    last: u64,
}
impl Clock {
    unsafe fn new() -> Result<Self, NvStatus> {
        let mut frequency = 0;
        let counter = unsafe { KeQueryPerformanceCounter(&mut frequency) };
        if frequency <= 0 || counter < 0 {
            return Err(NvStatus::INVALID_DATA);
        }
        Ok(Self {
            frequency: frequency as u64,
            origin: counter as u64,
            last: counter as u64,
        })
    }
    fn elapsed(&mut self) -> Result<u64, NvStatus> {
        let counter = unsafe { KeQueryPerformanceCounter(core::ptr::null_mut()) };
        if counter < 0 || (counter as u64) < self.last {
            return Err(NvStatus::INVALID_DATA);
        }
        let now = counter as u64;
        let us =
            scaled_microseconds(now - self.origin, self.frequency).ok_or(NvStatus::INVALID_DATA)?;
        self.last = now;
        Ok(us)
    }
}

/// Exact floor(ticks*1e6/frequency) without FP or 128-bit division helpers.
/// Positive native frequency is at most i64::MAX; the rare large remainder
/// uses binary quotient/remainder accumulation, whose sums stay below 2*freq.
pub(crate) fn scaled_microseconds(ticks: u64, frequency: u64) -> Option<u64> {
    if frequency == 0 || frequency > i64::MAX as u64 {
        return None;
    }
    let whole = (ticks / frequency).checked_mul(1_000_000)?;
    let remainder = ticks % frequency;
    let fraction = if let Some(product) = remainder.checked_mul(1_000_000) {
        product / frequency
    } else {
        let (mut quotient, mut carry) = (0u64, 0u64);
        for bit in (0..20).rev() {
            quotient *= 2;
            carry *= 2;
            if carry >= frequency {
                carry -= frequency;
                quotient += 1;
            }
            if (1_000_000u32 >> bit) & 1 != 0 {
                carry += remainder;
                if carry >= frequency {
                    carry -= frequency;
                    quotient += 1;
                }
            }
        }
        quotient
    };
    whole.checked_add(fraction)
}

/// Borrows one mapped engine and a caller-owned cancellation flag. No reset or
/// DMA runs during attachment. Its allowlist excludes clock/voltage/power and
/// CPU-start registers. It is not a GPU-presence detector or synchronization lock.
pub struct NativeFalconIo<'a> {
    mapping: &'a mut MappedBar0,
    cancelled: &'a AtomicBool,
    engine: AdaFalcon,
    clock: Clock,
    timeout_us: u64,
    operations: u32,
    revoked: bool,
}
impl<'a> NativeFalconIo<'a> {
    /// # Safety
    /// PASSIVE_LEVEL throughout use. Own the mapped OS resource and this engine
    /// exclusively; exclude full-chip reset/removal, concurrent MMIO/DMA and
    /// mapping teardown. Keep device/callback code alive and cancel before stop.
    /// Cancellation cannot abort an in-flight access or prove hardware presence.
    /// Select appropriate whole-session time and operation budgets. Real device
    /// use still requires isolated Windows validation of the complete boot path.
    pub unsafe fn attach(
        mapping: &'a mut MappedBar0,
        cancelled: &'a AtomicBool,
        engine: AdaFalcon,
        timeout_us: u64,
        operations: u32,
    ) -> Result<Self, NvStatus> {
        if timeout_us == 0
            || operations == 0
            || !mapping.contains_word(engine.secondary() + falcon_reset::BCR_CTRL)
        {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        if cancelled.load(Ordering::Acquire) {
            return Err(NvStatus::STATE_IN_USE);
        }
        let clock = unsafe { Clock::new() }?;
        Ok(Self {
            mapping,
            cancelled,
            engine,
            clock,
            timeout_us,
            operations,
            revoked: false,
        })
    }
    fn guard(&mut self) -> Result<u64, NvStatus> {
        if self.cancelled.load(Ordering::Acquire) {
            self.revoked = true;
        }
        if self.revoked {
            return Err(NvStatus::STATE_IN_USE);
        }
        if self.operations == 0 {
            return Err(NvStatus::TIMEOUT);
        }
        self.operations -= 1;
        let now = self.clock.elapsed()?;
        if now >= self.timeout_us {
            return Err(NvStatus::TIMEOUT);
        }
        Ok(now)
    }
    fn allowed(&self, register: u32, write: bool) -> bool {
        let b = self.engine.primary();
        let r = self.engine.secondary();
        if register == b + falcon_reset::ENGINE || register == r + falcon_reset::BCR_CTRL {
            return true;
        }
        if write {
            [
                falcon_dma::DMA_BASE,
                falcon_dma::DMA_BASE_HIGH,
                falcon_dma::DMA_MEMORY_OFFSET,
                falcon_dma::DMA_SOURCE_OFFSET,
                falcon_dma::DMA_COMMAND,
                falcon_reset::RM,
            ]
            .iter()
            .any(|offset| register == b + offset)
        } else {
            register == b + falcon_reset::HWCFG2 || register == b + falcon_dma::DMA_COMMAND
        }
    }
}
impl FalconDmaIo for NativeFalconIo<'_> {
    fn read32(&mut self, register: u32) -> Result<u32, NvStatus> {
        if !self.allowed(register, false) {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.guard()?;
        let value = self.mapping.read32_checked(register)?;
        if value == u32::MAX
            || value & falcon_reset::PRIV_ERROR_MASK == falcon_reset::PRIV_ERROR_VALUE
        {
            return Err(NvStatus::INVALID_DATA);
        }
        Ok(value)
    }
    fn write32(&mut self, register: u32, value: u32) -> Result<(), NvStatus> {
        if !self.allowed(register, true) {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.guard()?;
        self.mapping.write32_checked(register, value)
    }
}
impl FalconResetIo for NativeFalconIo<'_> {
    fn now_us(&mut self) -> Result<u64, NvStatus> {
        self.guard()
    }
    fn poll_step(&mut self) -> Result<(), NvStatus> {
        self.guard()?;
        unsafe { KeStallExecutionProcessor(1) };
        self.guard().map(|_| ())
    }
}
