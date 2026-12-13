// SPDX-License-Identifier: MIT
// Copyright (c) 2021-2025 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! GA102+/Ada HS staging/start/halt from public kernel_gsp_falcon_ga102.c and
//! kernel_falcon_tu102.c at f6913565. Not connected to native startup.
//! The native reset/DMA adapter intentionally does not permit these new registers.

use super::{
    falcon_dma::HsDmaPlan,
    falcon_reset::{self, AdaFalcon, FalconResetIo},
    fwsec::HsUcode,
};
use nv_win_abi::NvStatus;

pub const FBIF_OFFSET: u32 = 0x600;
pub const FBIF_CTL: u32 = 0x24;
pub const ALLOW_PHYSICAL_NO_CONTEXT: u32 = 0x80;
pub const TRANSCFG_MASK: u32 = 0x7;
pub const TRANSCFG_COHERENT_PHYSICAL: u32 = 0x5;
pub const DMACTL: u32 = 0x10c;
pub const BOOTVEC: u32 = 0x104;
pub const MAILBOX0: u32 = 0x40;
pub const MAILBOX1: u32 = 0x44;
pub const CPUCTL: u32 = 0x100;
pub const CPUCTL_ALIAS: u32 = 0x130;
pub const CPU_ALIAS_ENABLED: u32 = 0x40;
pub const CPU_START: u32 = 2;
pub const CPU_HALTED: u32 = 0x10;
pub const BROM_SIGNATURE: u32 = 0x210;
pub const BROM_ENGINE_MASK: u32 = 0x19c;
pub const BROM_UCODE_ID: u32 = 0x198;
pub const BROM_UCODE_MASK: u32 = 0xff;
pub const BROM_ALGORITHM: u32 = 0x180;
pub const BROM_RSA3K: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MailboxInputs {
    pub first: Option<u32>,
    pub second: Option<u32>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MailboxReadback {
    pub first: Option<Result<u32, NvStatus>>,
    pub second: Option<Result<u32, NvStatus>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum HsPhase {
    Context,
    TransferConfig,
    InstructionDma,
    DataDma,
    Pkc,
    BootVector,
    Mailboxes,
    Start,
    Halt,
    Readback,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsError {
    pub phase: HsPhase,
    pub status: NvStatus,
    pub mailboxes: MailboxReadback,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsHaltOutcome {
    pub mailboxes: MailboxReadback,
}
#[derive(Clone, Copy, Debug)]
pub struct HsLimits {
    dma_reads: u32,
    halt_timeout_us: u64,
    halt_reads: u32,
}
impl HsLimits {
    pub fn new(dma_reads: u32, halt_timeout_us: u64, halt_reads: u32) -> Result<Self, NvStatus> {
        if dma_reads == 0 || halt_timeout_us == 0 || halt_reads == 0 {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        Ok(Self {
            dma_reads,
            halt_timeout_us,
            halt_reads,
        })
    }
}

/// Immutable geometry/PKC plan. Construction does not authenticate source bytes,
/// prove DMA ownership/cache publication or establish that the engine is reset.
pub struct HsLaunchPlan {
    dma: HsDmaPlan,
    engine: AdaFalcon,
    signature: u32,
    engine_mask: u32,
    ucode_id: u32,
    bootvec: u32,
}
impl HsLaunchPlan {
    pub fn new(
        engine: AdaFalcon,
        u: &HsUcode,
        image_dma: u64,
        owned_bytes: usize,
    ) -> Result<Self, NvStatus> {
        let dma = HsDmaPlan::new(u, image_dma, owned_bytes)?;
        // V3/Booter images patch a signature in the loaded DMEM fragment. Reject
        // an unrelated image patch point or an unloaded signature before I/O.
        if u.dmem_base_img.checked_add(u.dmem_sign) != Some(u.sig_base_img)
            || u.dmem_sign
                .checked_add(u.sig_size)
                .is_none_or(|end| end > u.dmem_size)
        {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        Ok(Self {
            dma,
            engine,
            signature: u.dmem_sign,
            engine_mask: u.engine_id,
            ucode_id: u.ucode_id & BROM_UCODE_MASK,
            bootvec: u.boot_addr,
        })
    }
    pub const fn dma(&self) -> &HsDmaPlan {
        &self.dma
    }
    pub(crate) const fn is_sec2_profile(&self) -> bool {
        matches!(self.engine, AdaFalcon::Sec2) && self.engine_mask == 1
    }
    pub const fn engine(&self) -> AdaFalcon {
        self.engine
    }

    /// Caller must retain the prepared signed image/ADL mappings, establish CPU
    /// publication/coherency, exclusive engine ownership and a completed reset.
    /// Partial DMA or later CPU execution adds a quiescence obligation before
    /// releasing/reusing any backing. No automatic reset/retry is performed.
    /// Successful staging yields a non-Clone token borrowing both plan and I/O;
    /// CPU start cannot be reached through this API after a staging failure.
    #[inline(never)]
    pub fn stage<'a, H: FalconResetIo>(
        &'a self,
        io: &'a mut H,
        mailboxes: MailboxInputs,
        limits: HsLimits,
    ) -> Result<StagedHs<'a, H>, HsError> {
        let b = self.engine.primary();
        let r = self.engine.secondary();
        let fbif = b + FBIF_OFFSET;
        let error = |phase, status| HsError {
            phase,
            status,
            mailboxes: MailboxReadback::default(),
        };
        let control = read_control(io, fbif + FBIF_CTL).map_err(|e| error(HsPhase::Context, e))?;
        io.write32(fbif + FBIF_CTL, control | ALLOW_PHYSICAL_NO_CONTEXT)
            .map_err(|e| error(HsPhase::Context, e))?;
        io.write32(b + DMACTL, 0)
            .map_err(|e| error(HsPhase::Context, e))?;
        let config = read_control(io, fbif).map_err(|e| error(HsPhase::TransferConfig, e))?;
        io.write32(fbif, (config & !TRANSCFG_MASK) | TRANSCFG_COHERENT_PHYSICAL)
            .map_err(|e| error(HsPhase::TransferConfig, e))?;
        self.dma
            .imem()
            .execute(io, b, limits.dma_reads)
            .map_err(|e| error(HsPhase::InstructionDma, e))?;
        self.dma
            .dmem()
            .execute(io, b, limits.dma_reads)
            .map_err(|e| error(HsPhase::DataDma, e))?;
        for (offset, value) in [
            (BROM_SIGNATURE, self.signature),
            (BROM_ENGINE_MASK, self.engine_mask),
            (BROM_UCODE_ID, self.ucode_id),
            (BROM_ALGORITHM, BROM_RSA3K),
        ] {
            io.write32(r + offset, value)
                .map_err(|e| error(HsPhase::Pkc, e))?;
        }
        io.write32(b + BOOTVEC, self.bootvec)
            .map_err(|e| error(HsPhase::BootVector, e))?;
        for (offset, value) in [(MAILBOX0, mailboxes.first), (MAILBOX1, mailboxes.second)] {
            if let Some(value) = value {
                io.write32(b + offset, value)
                    .map_err(|e| error(HsPhase::Mailboxes, e))?;
            }
        }
        Ok(StagedHs {
            plan: self,
            io,
            mailboxes,
            limits,
        })
    }
}

/// Stage-only token; dropping it does not start a CPU or quiesce partial DMA.
/// This is not an authentication, firmware-ready or driver-ready certificate.
#[must_use = "staging does not start or authenticate firmware"]
pub struct StagedHs<'a, H: FalconResetIo> {
    plan: &'a HsLaunchPlan,
    io: &'a mut H,
    mailboxes: MailboxInputs,
    limits: HsLimits,
}
impl<H: FalconResetIo> StagedHs<'_, H> {
    /// Consume once to select CPUCTL/ALIAS and wait for halt. Halt alone does not
    /// establish signature/authentication/role success; callers must interpret
    /// mailboxes and role-specific scratch state separately. On any failure,
    /// hardware may remain active: do not free backing before proven quiescence.
    #[inline(never)]
    pub fn start_and_wait(self) -> Result<HsHaltOutcome, HsError> {
        let b = self.plan.engine.primary();
        let error = |phase, status| HsError {
            phase,
            status,
            mailboxes: MailboxReadback::default(),
        };
        let control = read_control(self.io, b + CPUCTL).map_err(|e| error(HsPhase::Start, e))?;
        let start = if control & CPU_ALIAS_ENABLED != 0 {
            CPUCTL_ALIAS
        } else {
            CPUCTL
        };
        self.io
            .write32(b + start, CPU_START)
            .map_err(|e| error(HsPhase::Start, e))?;
        let halted =
            wait_halt(self.io, b + CPUCTL, self.limits).map_err(|e| error(HsPhase::Halt, e))?;
        // As in the public helper, ordinary halt timeout still captures requested
        // mailboxes. Transport/clock failures above stop without follow-up I/O.
        let mut readback = MailboxReadback::default();
        let mut read_error = None;
        for (offset, wanted, out) in [
            (MAILBOX0, self.mailboxes.first, &mut readback.first),
            (MAILBOX1, self.mailboxes.second, &mut readback.second),
        ] {
            if wanted.is_some() {
                let result = self.io.read32(b + offset);
                *out = Some(result);
                if let Err(e) = result {
                    read_error = Some(e);
                    break;
                }
            }
        }
        if !halted {
            return Err(HsError {
                phase: HsPhase::Halt,
                status: NvStatus::TIMEOUT,
                mailboxes: readback,
            });
        }
        if let Some(status) = read_error {
            return Err(HsError {
                phase: HsPhase::Readback,
                status,
                mailboxes: readback,
            });
        }
        Ok(HsHaltOutcome {
            mailboxes: readback,
        })
    }
}
fn read_control(io: &mut impl FalconResetIo, register: u32) -> Result<u32, NvStatus> {
    let value = io.read32(register)?;
    if value == u32::MAX || value & falcon_reset::PRIV_ERROR_MASK == falcon_reset::PRIV_ERROR_VALUE
    {
        return Err(NvStatus::INVALID_DATA);
    }
    Ok(value)
}
fn wait_halt(
    io: &mut impl FalconResetIo,
    register: u32,
    limits: HsLimits,
) -> Result<bool, NvStatus> {
    let start = io.now_us()?;
    let mut previous = start;
    for index in 0..limits.halt_reads {
        if read_control(io, register)? & CPU_HALTED != 0 {
            return Ok(true);
        }
        let now = io.now_us()?;
        if now < previous {
            return Err(NvStatus::INVALID_DATA);
        }
        previous = now;
        if now - start >= limits.halt_timeout_us || index + 1 == limits.halt_reads {
            return Ok(false);
        }
        io.poll_step()?;
    }
    Ok(false)
}
