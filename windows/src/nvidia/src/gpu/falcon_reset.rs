// SPDX-License-Identifier: MIT
// Copyright (c) 2021-2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! GA102+/Ada secure engine reset and Falcon core selection, from published
//! NVIDIA falcon/sec2/GSP HALs at f6913565. Not called by native startup.
//! No firmware launch, PCI reset, readiness or authentication is performed.

use super::falcon_dma::FalconDmaIo;
use nv_win_abi::NvStatus;

pub const GSP_BASE: u32 = 0x0011_0000;
pub const SEC2_BASE: u32 = 0x0084_0000;
pub const SECONDARY_OFFSET: u32 = 0x1000;
pub const HWCFG2: u32 = 0xf4;
pub const ENGINE: u32 = 0x3c0;
pub const RM: u32 = 0x84;
pub const BCR_CTRL: u32 = 0x668;
pub const RESET_READY: u32 = 0x8000_0000;
pub const MEM_SCRUBBING: u32 = 0x1000;
pub const RISCV_ENABLED: u32 = 0x400;
pub const CORE_RISCV: u32 = 0x10;
pub const CORE_VALID: u32 = 1;
pub const PRIV_ERROR_MASK: u32 = 0xffff_0000;
pub const PRIV_ERROR_VALUE: u32 = 0xbadf_0000;
pub const RESET_PROPAGATION_READS: u32 = 10;
pub const PRE_RESET_TIMEOUT_US: u64 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdaFalcon {
    Gsp,
    Sec2,
}
impl AdaFalcon {
    pub const fn primary(self) -> u32 {
        match self {
            Self::Gsp => GSP_BASE,
            Self::Sec2 => SEC2_BASE,
        }
    }
    pub const fn secondary(self) -> u32 {
        self.primary() + SECONDARY_OFFSET
    }
}

/// A native implementation must preserve mapping/engine ownership, exclude
/// full-chip reset/removal, and propagate access/lifecycle failures. Provide a
/// monotonic microsecond clock and an IRQL-appropriate bounded poll step. This
/// trait does not itself authorize real hardware execution or supply OS policy.
pub trait FalconResetIo: FalconDmaIo {
    fn now_us(&mut self) -> Result<u64, NvStatus>;
    fn poll_step(&mut self) -> Result<(), NvStatus>;
}

#[derive(Clone, Copy, Debug)]
pub struct ResetBudget {
    timeout_us: u64,
    max_reads: u32,
}
impl ResetBudget {
    /// Applies to each scrub/core-switch poll; pre-reset uses the published
    /// 150-us silicon wait. max_reads additionally terminates a stalled clock.
    pub fn new(timeout_us: u64, max_reads: u32) -> Result<Self, NvStatus> {
        if timeout_us == 0 || max_reads == 0 {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        Ok(Self {
            timeout_us,
            max_reads,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ResetPhase {
    PreReset,
    AssertReset,
    DeassertReset,
    Scrub,
    CoreSelect,
    ProgramRm,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetError {
    pub phase: ResetPhase,
    pub status: NvStatus,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreSelection {
    Unavailable,
    AlreadyFalcon,
    Switched,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetReport {
    /// A false RESET_READY is a documented HW workaround: timeout is recorded
    /// and reset proceeds. Actual read/clock failures still abort immediately.
    pub pre_reset_ready: bool,
    pub core_selection: CoreSelection,
}

/// One engine reset, ten propagation reads after each edge, HWCFG2 scrub wait,
/// conditional RISC-V-to-Falcon switch, then RM chip identity. The caller must
/// establish exclusive physical-device access and valid lifecycle state first.
/// Core-switch timeout is returned rather than following the public void HAL's
/// log-and-continue behavior. A successful reset does not mean firmware ready.
#[inline(never)]
pub fn reset(
    io: &mut impl FalconResetIo,
    engine: AdaFalcon,
    chip_id: u32,
    budget: ResetBudget,
) -> Result<ResetReport, ResetError> {
    let primary = engine.primary();
    let pre = ResetBudget {
        timeout_us: PRE_RESET_TIMEOUT_US,
        ..budget
    };
    let pre_reset_ready =
        match wait(io, primary + HWCFG2, RESET_READY, RESET_READY, pre).map_err(|status| {
            ResetError {
                phase: ResetPhase::PreReset,
                status,
            }
        })? {
            WaitResult::Matched => true,
            WaitResult::Deadline => false,
            WaitResult::ReadLimit => {
                return Err(ResetError {
                    phase: ResetPhase::PreReset,
                    status: NvStatus::TIMEOUT,
                })
            }
        };
    for (value, phase) in [(1, ResetPhase::AssertReset), (0, ResetPhase::DeassertReset)] {
        edge(io, primary + ENGINE, value).map_err(|status| ResetError { phase, status })?;
    }
    let scrubbed =
        wait(io, primary + HWCFG2, MEM_SCRUBBING, 0, budget).map_err(|status| ResetError {
            phase: ResetPhase::Scrub,
            status,
        })?;
    if scrubbed != WaitResult::Matched {
        return Err(ResetError {
            phase: ResetPhase::Scrub,
            status: NvStatus::TIMEOUT,
        });
    }
    let core_selection = switch(io, engine, budget).map_err(|status| ResetError {
        phase: ResetPhase::CoreSelect,
        status,
    })?;
    io.write32(primary + RM, chip_id)
        .map_err(|status| ResetError {
            phase: ResetPhase::ProgramRm,
            status,
        })?;
    Ok(ResetReport {
        pre_reset_ready,
        core_selection,
    })
}

fn edge(io: &mut impl FalconResetIo, register: u32, value: u32) -> Result<(), NvStatus> {
    let original = io.read32(register)?;
    io.write32(register, (original & !1) | value)?;
    for _ in 0..RESET_PROPAGATION_READS {
        let _ = io.read32(register)?;
    }
    Ok(())
}
fn switch(
    io: &mut impl FalconResetIo,
    engine: AdaFalcon,
    budget: ResetBudget,
) -> Result<CoreSelection, NvStatus> {
    if io.read32(engine.primary() + HWCFG2)? & RISCV_ENABLED == 0 {
        return Ok(CoreSelection::Unavailable);
    }
    let bcr = engine.secondary() + BCR_CTRL;
    if read_control(io, bcr)? & CORE_RISCV == 0 {
        return Ok(CoreSelection::AlreadyFalcon);
    }
    io.write32(bcr, 0)?;
    if wait(io, bcr, CORE_VALID, CORE_VALID, budget)? != WaitResult::Matched {
        return Err(NvStatus::TIMEOUT);
    }
    Ok(CoreSelection::Switched)
}

#[derive(PartialEq, Eq)]
enum WaitResult {
    Matched,
    Deadline,
    ReadLimit,
}

/// Distinguish deadline from a stalled-clock read bound. Transport errors stay
/// Err even when the provider's status is TIMEOUT (never ignored as the WAR).
fn wait(
    io: &mut impl FalconResetIo,
    register: u32,
    mask: u32,
    value: u32,
    budget: ResetBudget,
) -> Result<WaitResult, NvStatus> {
    let start = io.now_us()?;
    let mut previous = start;
    for index in 0..budget.max_reads {
        if read_control(io, register)? & mask == value {
            return Ok(WaitResult::Matched);
        }
        let now = io.now_us()?;
        if now < previous {
            return Err(NvStatus::INVALID_DATA);
        }
        previous = now;
        if now - start >= budget.timeout_us {
            return Ok(WaitResult::Deadline);
        }
        if index + 1 == budget.max_reads {
            return Ok(WaitResult::ReadLimit);
        }
        io.poll_step()?;
    }
    Ok(WaitResult::ReadLimit)
}

/// The published IsRiscvSelected predicate recognizes this PRIV error prefix.
/// A blocked/invalid BCR read cannot establish successful Falcon selection.
fn read_control(io: &mut impl FalconResetIo, register: u32) -> Result<u32, NvStatus> {
    let value = io.read32(register)?;
    if (register == GSP_BASE + SECONDARY_OFFSET + BCR_CTRL
        || register == SEC2_BASE + SECONDARY_OFFSET + BCR_CTRL)
        && (value & PRIV_ERROR_MASK == PRIV_ERROR_VALUE || value == u32::MAX)
    {
        return Err(NvStatus::INVALID_DATA);
    }
    Ok(value)
}
