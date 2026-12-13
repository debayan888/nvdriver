// SPDX-License-Identifier: MIT
// Copyright (c) 2022-2025 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Public Ada scrubber and Turing+ Booter role checks at f6913565. Offline only;
//! neither role success nor a skip establishes GSP/driver readiness. Native
//! startup and the restricted native MMIO allowlist do not enable these paths.
use super::{
    falcon_hs::{HsError, HsHaltOutcome, HsLaunchPlan, HsLimits, MailboxInputs, MailboxReadback},
    falcon_reset::{self, AdaFalcon, FalconResetIo, ResetBudget, ResetError, ResetReport},
};
use nv_win_abi::NvStatus;

pub const SCRUBBER_SCRATCH: u32 = 0x0011_80fc;
pub const SCRUBBER_SHIFT: u32 = 29;
pub const SCRUBBER_MASK: u32 = 7;
pub const SCRUBBER_DONE: u32 = 3;
pub const WPR2_ADDR_HI: u32 = 0x001f_a828;
pub const WPR2_VALUE_MASK: u32 = 0xffff_fff0;
pub const UNLOAD_ARGUMENT: u32 = 0xff;
pub const GC6_UNLOAD_ARGUMENT: u32 = 0xdead_dead;
pub const ROLE_FAILED: NvStatus = NvStatus(0xffff);
pub const INVALID_STATE: NvStatus = NvStatus(0x40);
pub const GPU_IN_FULLCHIP_RESET: NvStatus = NvStatus(0x10);
const MAILBOX0: u32 = falcon_reset::SEC2_BASE + super::falcon_hs::MAILBOX0;
const MAILBOX1: u32 = falcon_reset::SEC2_BASE + super::falcon_hs::MAILBOX1;

/// Explicit oracle boundaries. A native provider must preserve exclusive engine,
/// mapping, image ownership/coherency and physical lifecycle through every call.
/// Errors must propagate; successful returns cannot be synthesized from a halt
/// without the requested mailbox reads. No method establishes DMA quiescence.
pub trait HsRoleIo {
    fn read32(&mut self, register: u32) -> Result<u32, NvStatus>;
    fn reset_sec2(&mut self) -> Result<ResetReport, ResetError>;
    fn execute_hs(
        &mut self,
        plan: &HsLaunchPlan,
        inputs: MailboxInputs,
    ) -> Result<HsHaltOutcome, HsError>;
}

/// Binds role operations to the actual bounded reset and HS core implementations.
/// Construction performs no I/O or policy authorization. Keep prepared images
/// and all mappings alive and publish coherent bytes before use. Partial DMA or
/// CPU failure requires proven hardware quiescence before backing release/reuse.
/// This adapter does not expand a native transport's register permissions.
pub struct CoreRoleIo<'a, H: FalconResetIo> {
    io: &'a mut H,
    chip_id: u32,
    reset_budget: ResetBudget,
    hs_limits: HsLimits,
}
impl<'a, H: FalconResetIo> CoreRoleIo<'a, H> {
    pub fn new(
        io: &'a mut H,
        chip_id: u32,
        reset_budget: ResetBudget,
        hs_limits: HsLimits,
    ) -> Self {
        Self {
            io,
            chip_id,
            reset_budget,
            hs_limits,
        }
    }
}
impl<H: FalconResetIo> HsRoleIo for CoreRoleIo<'_, H> {
    fn read32(&mut self, register: u32) -> Result<u32, NvStatus> {
        self.io.read32(register)
    }
    fn reset_sec2(&mut self) -> Result<ResetReport, ResetError> {
        falcon_reset::reset(self.io, AdaFalcon::Sec2, self.chip_id, self.reset_budget)
    }
    fn execute_hs(
        &mut self,
        plan: &HsLaunchPlan,
        inputs: MailboxInputs,
    ) -> Result<HsHaltOutcome, HsError> {
        if !plan.is_sec2_profile() {
            return Err(HsError {
                phase: super::falcon_hs::HsPhase::Context,
                status: NvStatus::NOT_SUPPORTED,
                mailboxes: MailboxReadback::default(),
            });
        }
        plan.stage(self.io, inputs, self.hs_limits)?
            .start_and_wait()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum RolePhase {
    Precondition,
    ScrubberBefore,
    WprBefore,
    Reset,
    BeforeMailboxes,
    Hs,
    ResultMailboxes,
    ScrubberAfter,
    WprAfter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoleError {
    pub phase: RolePhase,
    pub status: NvStatus,
    pub reset: Option<ResetError>,
    pub hs: Option<HsError>,
    /// Requested mailbox reads for BeforeMailboxes, Hs or ResultMailboxes.
    pub mailboxes: MailboxReadback,
}
impl RoleError {
    fn new(phase: RolePhase, status: NvStatus) -> Self {
        Self {
            phase,
            status,
            reset: None,
            hs: None,
            mailboxes: MailboxReadback::default(),
        }
    }
    fn with_mailboxes(mut self, mailboxes: MailboxReadback) -> Self {
        self.mailboxes = mailboxes;
        self
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleOutcome {
    Skipped,
    Executed {
        before: MailboxReadback,
        after: MailboxReadback,
    },
}
/// These facts must be acquired under a live device/lifecycle exclusion protocol.
/// They are not a lock or a guarantee that reset/removal cannot occur later.
#[derive(Clone, Copy, Debug)]
pub struct UnloadState {
    pub entering_gc6: bool,
    pub full_chip_reset: bool,
}

fn image(plan: Option<&HsLaunchPlan>) -> Result<&HsLaunchPlan, RoleError> {
    let plan = plan.ok_or_else(|| RoleError::new(RolePhase::Precondition, INVALID_STATE))?;
    if !plan.is_sec2_profile() {
        return Err(RoleError::new(
            RolePhase::Precondition,
            NvStatus::NOT_SUPPORTED,
        ));
    }
    Ok(plan)
}
fn reset(io: &mut impl HsRoleIo) -> Result<(), RoleError> {
    io.reset_sec2().map(|_| ()).map_err(|e| RoleError {
        phase: RolePhase::Reset,
        status: e.status,
        reset: Some(e),
        hs: None,
        mailboxes: MailboxReadback::default(),
    })
}
fn execute(
    io: &mut impl HsRoleIo,
    plan: &HsLaunchPlan,
    inputs: MailboxInputs,
) -> Result<HsHaltOutcome, RoleError> {
    io.execute_hs(plan, inputs).map_err(|e| RoleError {
        phase: RolePhase::Hs,
        status: e.status,
        reset: None,
        hs: Some(e),
        mailboxes: e.mailboxes,
    })
}
fn control(io: &mut impl HsRoleIo, register: u32, phase: RolePhase) -> Result<u32, RoleError> {
    let word = io.read32(register).map_err(|e| RoleError::new(phase, e))?;
    if word == u32::MAX || word & falcon_reset::PRIV_ERROR_MASK == falcon_reset::PRIV_ERROR_VALUE {
        return Err(RoleError::new(phase, NvStatus::INVALID_DATA));
    }
    Ok(word)
}
fn scrubbed(io: &mut impl HsRoleIo, phase: RolePhase) -> Result<bool, RoleError> {
    Ok(
        ((control(io, SCRUBBER_SCRATCH, phase)? >> SCRUBBER_SHIFT) & SCRUBBER_MASK)
            >= SCRUBBER_DONE,
    )
}
fn wpr_up(io: &mut impl HsRoleIo, phase: RolePhase) -> Result<bool, RoleError> {
    Ok(control(io, WPR2_ADDR_HI, phase)? & WPR2_VALUE_MASK != 0)
}
fn address_inputs(address: u64) -> MailboxInputs {
    MailboxInputs {
        first: Some(address as u32),
        second: Some((address >> 32) as u32),
    }
}
fn booter(
    io: &mut impl HsRoleIo,
    plan: &HsLaunchPlan,
    inputs: MailboxInputs,
) -> Result<RoleOutcome, RoleError> {
    let mut before = MailboxReadback::default();
    for (register, first) in [(MAILBOX0, true), (MAILBOX1, false)] {
        let result = io.read32(register);
        if first {
            before.first = Some(result);
        } else {
            before.second = Some(result);
        }
        if let Err(status) = result {
            return Err(RoleError::new(RolePhase::BeforeMailboxes, status).with_mailboxes(before));
        }
    }
    let after = execute(io, plan, inputs)?.mailboxes;
    // Both pointers were requested. An absent/error readback is not success even
    // if a faulty provider returns an overall OK. Mailbox1 is diagnostic only.
    let error = |status| RoleError::new(RolePhase::ResultMailboxes, status).with_mailboxes(after);
    let first = after
        .first
        .ok_or_else(|| error(NvStatus::INVALID_DATA))?
        .map_err(error)?;
    after
        .second
        .ok_or_else(|| error(NvStatus::INVALID_DATA))?
        .map_err(error)?;
    if first != 0 {
        return Err(error(ROLE_FAILED));
    }
    Ok(RoleOutcome::Executed { before, after })
}
/// Public Ada completion check, optional skip, reset, HS execution, then mandatory
/// completion recheck. The handoff field is never written or forged by this code.
#[inline(never)]
pub fn scrubber_if_needed(
    io: &mut impl HsRoleIo,
    plan: Option<&HsLaunchPlan>,
) -> Result<RoleOutcome, RoleError> {
    if scrubbed(io, RolePhase::ScrubberBefore)? {
        return Ok(RoleOutcome::Skipped);
    }
    let plan = image(plan)?;
    reset(io)?;
    let after = execute(io, plan, MailboxInputs::default())?.mailboxes;
    if !scrubbed(io, RolePhase::ScrubberAfter)? {
        return Err(RoleError::new(RolePhase::ScrubberAfter, ROLE_FAILED));
    }
    Ok(RoleOutcome::Executed {
        before: MailboxReadback::default(),
        after,
    })
}
/// Booter result checks only. A successful result is not GSP/driver-ready evidence.
#[inline(never)]
pub fn booter_load(
    io: &mut impl HsRoleIo,
    plan: Option<&HsLaunchPlan>,
    argument: u64,
) -> Result<RoleOutcome, RoleError> {
    let plan = image(plan)?;
    reset(io)?;
    booter(io, plan, address_inputs(argument))
}
/// Strictly stops on reset error, unlike the public unload wrapper's assertion-
/// only continuation. No automatic retry/recovery or backing release is performed.
#[inline(never)]
pub fn booter_unload_if_needed(
    io: &mut impl HsRoleIo,
    plan: Option<&HsLaunchPlan>,
    argument: u64,
    state: UnloadState,
) -> Result<RoleOutcome, RoleError> {
    if state.full_chip_reset {
        return Err(RoleError::new(
            RolePhase::Precondition,
            GPU_IN_FULLCHIP_RESET,
        ));
    }
    if !wpr_up(io, RolePhase::WprBefore)? {
        return Ok(RoleOutcome::Skipped);
    }
    let plan = image(plan)?;
    reset(io)?;
    let default = if state.entering_gc6 {
        GC6_UNLOAD_ARGUMENT
    } else {
        UNLOAD_ARGUMENT
    };
    let inputs = if argument != 0 {
        address_inputs(argument)
    } else {
        MailboxInputs {
            first: Some(default),
            second: Some(default),
        }
    };
    let result = booter(io, plan, inputs)?;
    if wpr_up(io, RolePhase::WprAfter)? != state.entering_gc6 {
        return Err(RoleError::new(RolePhase::WprAfter, ROLE_FAILED));
    }
    Ok(result)
}
