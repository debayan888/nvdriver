// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! CPU-only Ada artifact bundle preparation. Roles mirror the external resources
//! used by the MIT Linux ga10x_gsp.rs; no resource, fuse value or policy is guessed.
//! Parsing does not authenticate firmware, prove release/OEM compatibility or
//! enable a native boot path. All borrowed source bytes remain unchanged.

use super::ada_wpr::{AdaWprPlan, FramebufferInputs, SysmemBuffers};
use super::boot_artifacts::{parse_booter, BooterPlan, RiscvBootImage};
use super::chip_arch::ArchFamily;
use super::ga10x_gsp::LayoutError;
use super::gsp_image::{GspElfImage, ImageError};
use super::gsp_payload::PayloadPlan;
use nv_win_abi::NvStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactRole {
    Gsp,
    BooterLoad,
    BooterUnload,
    RiscvBootloader,
    Scrubber,
}

#[derive(Clone, Copy, Debug)]
pub struct AdaArtifactBytes<'a> {
    pub gsp: &'a [u8],
    pub booter_load: &'a [u8],
    pub booter_unload: &'a [u8],
    pub riscv_bootloader: &'a [u8],
    pub scrubber: &'a [u8],
}

/// Actual values must be acquired by the platform owner for each descriptor's
/// selected fuse register. Zero is an explicit observed value, not a default.
#[derive(Clone, Copy, Debug)]
pub struct AdaSignatureFuses {
    pub booter_load: u32,
    pub booter_unload: u32,
    pub scrubber: u32,
}

/// Descriptor-derived register offsets, not values read from a GPU. The native
/// owner must validate access and propagate read failures rather than substitute 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdaSignatureRegisters {
    pub booter_load: u32,
    pub booter_unload: u32,
    pub scrubber: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactParseCause {
    Container(ImageError),
    Payload(NvStatus),
    Layout(LayoutError),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtifactParseError {
    pub role: ArtifactRole,
    pub cause: ArtifactParseCause,
}

// Pinned public AD102 Booter and AD10X secure scrubber PATCH_META.
// Load and Unload share the same ID. Their provenance remains a separate check.
fn check_sec2_role(role: ArtifactRole, ucode: &super::fwsec::HsUcode) -> Result<(), LayoutError> {
    let id = match role {
        ArtifactRole::BooterLoad | ArtifactRole::BooterUnload => 3,
        ArtifactRole::Scrubber => 13,
        _ => return Err(LayoutError::Unsupported),
    };
    if ucode.engine_id != 1 || ucode.ucode_id != id {
        return Err(LayoutError::Unsupported);
    }
    Ok(())
}

impl AdaArtifactBytes<'_> {
    pub fn signature_registers(&self) -> Result<AdaSignatureRegisters, ArtifactParseError> {
        let register = |bytes, role| {
            parse_booter(bytes)
                .and_then(|layout| {
                    check_sec2_role(role, &layout.ucode)?;
                    layout.ucode.fuse_register()
                })
                .map_err(|cause| ArtifactParseError {
                    role,
                    cause: ArtifactParseCause::Layout(cause),
                })
        };
        Ok(AdaSignatureRegisters {
            booter_load: register(self.booter_load, ArtifactRole::BooterLoad)?,
            booter_unload: register(self.booter_unload, ArtifactRole::BooterUnload)?,
            scrubber: register(self.scrubber, ArtifactRole::Scrubber)?,
        })
    }
}

#[derive(Debug)]
pub struct AdaArtifactPlan<'a> {
    payload: PayloadPlan<'a>,
    booter_load: BooterPlan<'a>,
    booter_unload: BooterPlan<'a>,
    bootloader: RiscvBootImage<'a>,
    scrubber: BooterPlan<'a>,
}

impl<'a> AdaArtifactPlan<'a> {
    /// The release must come from an independent driver package policy.
    /// Never derive it from the supplied container or the Windows display version.
    pub fn parse(
        bytes: AdaArtifactBytes<'a>,
        fuses: AdaSignatureFuses,
        cc_mode: bool,
        expected_release: &str,
    ) -> Result<Self, ArtifactParseError> {
        let image =
            GspElfImage::parse_for_release(bytes.gsp, ArchFamily::Ada, cc_mode, expected_release)
                .map_err(|reason| ArtifactParseError {
                role: ArtifactRole::Gsp,
                cause: ArtifactParseCause::Container(reason),
            })?;
        let payload = PayloadPlan::from_sections(image).map_err(|cause| ArtifactParseError {
            role: ArtifactRole::Gsp,
            cause: ArtifactParseCause::Payload(cause),
        })?;
        let booter = |blob, fuse, role| {
            BooterPlan::from_blob(blob, fuse)
                .and_then(|plan| {
                    check_sec2_role(role, &plan.layout().ucode)?;
                    Ok(plan)
                })
                .map_err(|cause| ArtifactParseError {
                    role,
                    cause: ArtifactParseCause::Layout(cause),
                })
        };
        let booter_load = booter(
            bytes.booter_load,
            fuses.booter_load,
            ArtifactRole::BooterLoad,
        )?;
        let booter_unload = booter(
            bytes.booter_unload,
            fuses.booter_unload,
            ArtifactRole::BooterUnload,
        )?;
        let bootloader = RiscvBootImage::from_wrapper(bytes.riscv_bootloader).map_err(|cause| {
            ArtifactParseError {
                role: ArtifactRole::RiscvBootloader,
                cause: ArtifactParseCause::Layout(cause),
            }
        })?;
        let scrubber = booter(bytes.scrubber, fuses.scrubber, ArtifactRole::Scrubber)?;
        Ok(Self {
            payload,
            booter_load,
            booter_unload,
            bootloader,
            scrubber,
        })
    }
    pub const fn payload(&self) -> &PayloadPlan<'a> {
        &self.payload
    }
    pub const fn booter_load(&self) -> &BooterPlan<'a> {
        &self.booter_load
    }
    pub const fn booter_unload(&self) -> &BooterPlan<'a> {
        &self.booter_unload
    }
    pub const fn bootloader(&self) -> &RiscvBootImage<'a> {
        &self.bootloader
    }
    pub const fn scrubber(&self) -> &BooterPlan<'a> {
        &self.scrubber
    }

    /// The native owner must establish memory ownership and verified platform
    /// parameters separately; this produces bytes/geometry, never readiness.
    pub fn handoff(
        &self,
        platform: FramebufferInputs,
        addresses: SysmemBuffers,
    ) -> Result<AdaWprPlan<'_>, LayoutError> {
        AdaWprPlan::new(platform, &self.payload, &self.bootloader, addresses)
    }
}
