// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Ada boot handoff preparation, adapted from the MIT Linux
//! `gsp_boot::init_wpr_meta_tu102` at 5879d3b33b13a10df22b403927027ca7c19111af.
//! The top-down algorithm is corroborated by public `kgspPopulateWprMeta_TU102`.
//!
//! Pure preparation only: no allocation, MMIO, DMA mapping, firmware execution or
//! readiness transition. Platform properties must come from verified discovery,
//! not nominal VRAM capacity or guessed defaults. Native Ada startup is unchanged.

use super::boot_artifacts::RiscvBootImage;
use super::fwsec::{FwsecCommand, FwsecV3Plan};
use super::ga10x_gsp::LayoutError;
use super::gsp_boot::{
    GspFwWprMeta, PageRun, DEFAULT_VGA_WORKSPACE_SIZE, GH100_VGA_WORKSPACE_SIZE,
    GSP_FW_WPR_META_FLAG_BOOST_CLOCKS, GSP_FW_WPR_META_MAGIC, GSP_FW_WPR_META_REVISION,
    WPR2_META_GUARD_SIZE,
};
use super::gsp_payload::{PayloadPlan, PayloadSink, PayloadSizes, CRASH_REPORT_BYTES};
use nv_win_abi::NvStatus;

const MB: u64 = 1 << 20;

/// Resolved platform policy/discovery values. No defaults are supplied here.
/// Heap sizing, MMU-lock discovery, recovery margin, scrubber requirements and
/// register/VBIOS decoding are separate platform operations.
#[derive(Clone, Copy, Debug)]
pub struct FramebufferInputs {
    pub fb_size: u64,
    pub vga_workspace_offset: Option<u64>,
    pub mmu_lock_start: Option<u64>,
    pub top_reserved_size: u64,
    pub frts_size: u64,
    pub non_wpr_heap_size: u64,
    pub wpr_heap_size: u64,
    pub vf_partition_count: u8,
    pub boost_clocks: bool,
    pub paging_config: u16,
}

/// Device-visible addresses of independent, owned allocations. Alignment and
/// arithmetic checks do not establish Windows DMA-remapping/IOMMU ownership.
/// This producer includes a 4 KiB CrashCat buffer, matching PayloadPlan::write.
#[derive(Clone, Copy, Debug)]
pub struct SysmemBuffers {
    /// 4 KiB allocation used as the normal-boot Booter Load argument.
    pub metadata: u64,
    pub page_tables: u64,
    pub bootloader: u64,
    pub signature: u64,
    pub crash_report: u64,
}

#[derive(Clone, Copy, Debug)]
struct Extent {
    start: u64,
    end: u64,
}
impl Extent {
    fn new(start: u64, bytes: u64, alignment: u64) -> Result<Self, LayoutError> {
        if bytes == 0 || start & (alignment - 1) != 0 {
            return Err(LayoutError::BadLayout);
        }
        Ok(Self {
            start,
            end: start.checked_add(bytes).ok_or(LayoutError::BadLayout)?,
        })
    }
    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

fn aligned_up(bytes: u64, alignment: u64) -> Result<u64, LayoutError> {
    Ok(bytes
        .checked_add(alignment - 1)
        .ok_or(LayoutError::BadLayout)?
        & !(alignment - 1))
}
fn subtract_aligned(top: u64, bytes: u64, alignment: u64) -> Result<u64, LayoutError> {
    Ok(top.checked_sub(bytes).ok_or(LayoutError::BadLayout)? & !(alignment - 1))
}

/// Normal-boot Ada FRTS occupies the final 256 pages of the WPR.
/// Only a successful handoff can supply this non-copyable region.
#[derive(Debug)]
pub struct AdaFrtsRegion {
    offset: u64,
}

/// Post-halt observations only. None proves firmware authenticity or DMA quiescence.
#[derive(Debug, PartialEq, Eq)]
pub enum FrtsError {
    Read {
        register: u32,
        status: NvStatus,
    },
    Firmware(u16),
    MissingWpr,
    WrongStart {
        expected_page: u32,
        observed_page: u32,
    },
}

const FRTS_SCRATCH: u32 = 0x1438;
const WPR2_LO: u32 = 0x001f_a824;
const WPR2_PAGE_BITS: u32 = 28;

impl AdaFrtsRegion {
    /// Compare observations in the public FWSEC FRTS completion order.
    /// The caller must establish successful HS execution separately.
    pub fn check_completion(
        &self,
        mut read: impl FnMut(u32) -> Result<u32, NvStatus>,
    ) -> Result<(), FrtsError> {
        use super::ada_hs_role::{WPR2_ADDR_HI, WPR2_VALUE_MASK};
        use super::falcon_reset::{PRIV_ERROR_MASK, PRIV_ERROR_VALUE};
        let mut control = |register| {
            let value = read(register).map_err(|status| FrtsError::Read { register, status })?;
            if value == u32::MAX || value & PRIV_ERROR_MASK == PRIV_ERROR_VALUE {
                return Err(FrtsError::Read {
                    register,
                    status: NvStatus::INVALID_DATA,
                });
            }
            Ok(value)
        };
        let error = (control(FRTS_SCRATCH)? >> 16) as u16;
        if error != 0 {
            return Err(FrtsError::Firmware(error));
        }
        if control(WPR2_ADDR_HI)? & WPR2_VALUE_MASK == 0 {
            return Err(FrtsError::MissingWpr);
        }
        let observed_page = (control(WPR2_LO)? & WPR2_VALUE_MASK) >> 4;
        let expected_page = (self.offset >> 12) as u32;
        if observed_page != expected_page {
            return Err(FrtsError::WrongStart {
                expected_page,
                observed_page,
            });
        }
        Ok(())
    }
}

impl AdaFrtsRegion {
    fn from_metadata(m: &GspFwWprMeta) -> Result<Self, LayoutError> {
        // The command has a u32 page index, but WPR2 exposes only 28 bits. Check
        // the last occupied page too, without narrowing or rounding.
        let end = m
            .frts_offset
            .checked_add(m.frts_size)
            .ok_or(LayoutError::BadLayout)?;
        if m.frts_size != MB
            || m.frts_offset == 0
            || !m.frts_offset.is_multiple_of(4096)
            || end != m.gsp_fw_wpr_end
            || end > m.fb_size
            || end > (1u64 << (WPR2_PAGE_BITS + 12))
        {
            return Err(LayoutError::BadLayout);
        }
        Ok(Self {
            offset: m.frts_offset,
        })
    }

    pub const fn framebuffer_offset(&self) -> u64 {
        self.offset
    }

    /// Borrow both the validated region and ROM for the command's lifetime.
    pub fn plan<'a>(&'a self, rom: &'a [u8], fuse: u32) -> Result<FwsecV3Plan<'a>, LayoutError> {
        FwsecV3Plan::from_vbios(
            rom,
            fuse,
            FwsecCommand::Frts {
                framebuffer_offset: self.offset,
            },
        )
    }
}

/// Binds parsed artifacts, their sizes, sysmem addresses and FB geometry into
/// one immutable handoff. The metadata's verified/boot-count fields remain zero.
/// It does not attest release compatibility, authentication or memory ownership.
#[derive(Debug)]
pub struct AdaWprPlan<'a> {
    metadata: GspFwWprMeta,
    frts: AdaFrtsRegion,
    payload: &'a PayloadPlan<'a>,
    bootloader: &'a RiscvBootImage<'a>,
    addresses: SysmemBuffers,
    extents: [Extent; 5],
}

impl<'a> AdaWprPlan<'a> {
    pub fn new(
        platform: FramebufferInputs,
        payload: &'a PayloadPlan<'a>,
        bootloader: &'a RiscvBootImage<'a>,
        addresses: SysmemBuffers,
    ) -> Result<Self, LayoutError> {
        let sizes = payload.sizes();
        let extents = [
            // kgspAllocBootArgs_TU102 uses a separate 4 KiB-aligned page;
            // _kgspGetBooterLoadArgs returns its GPU-visible address at normal boot.
            Extent::new(addresses.metadata, 4096, 4096)?,
            Extent::new(addresses.page_tables, sizes.page_table_bytes, 4096)?,
            Extent::new(
                addresses.bootloader,
                bootloader.allocation_bytes() as u64,
                4096,
            )?,
            Extent::new(addresses.signature, sizes.signature_alloc_bytes, 256)?,
            Extent::new(addresses.crash_report, CRASH_REPORT_BYTES as u64, 4096)?,
        ];
        for (index, extent) in extents.iter().enumerate() {
            if extents[index + 1..]
                .iter()
                .any(|other| extent.overlaps(*other))
            {
                return Err(LayoutError::BadLayout);
            }
        }
        if platform.fb_size & (MB - 1) != 0 || platform.wpr_heap_size == 0 {
            return Err(LayoutError::BadLayout);
        }
        let default_vga = platform
            .fb_size
            .checked_sub(DEFAULT_VGA_WORKSPACE_SIZE)
            .ok_or(LayoutError::BadLayout)?;
        let vga = match platform.vga_workspace_offset {
            Some(offset) if offset > platform.fb_size => return Err(LayoutError::BadLayout),
            Some(offset) if offset >= default_vga => offset,
            Some(_) => platform
                .fb_size
                .checked_sub(GH100_VGA_WORKSPACE_SIZE)
                .ok_or(LayoutError::BadLayout)?,
            None => default_vga,
        };
        let top = platform
            .mmu_lock_start
            .map_or(vga, |locked| locked.min(vga));
        let mut metadata = GspFwWprMeta::zeroed();
        metadata.fb_size = platform.fb_size;
        metadata.vga_workspace_offset = vga;
        metadata.vga_workspace_size = platform.fb_size - vga;
        metadata.gsp_fw_wpr_end = subtract_aligned(top, platform.top_reserved_size, 0x2_0000)?;
        metadata.frts_size = platform.frts_size;
        metadata.frts_offset = metadata
            .gsp_fw_wpr_end
            .checked_sub(platform.frts_size)
            .ok_or(LayoutError::BadLayout)?;
        let frts = AdaFrtsRegion::from_metadata(&metadata)?;
        metadata.size_of_bootloader = bootloader.image().len() as u64;
        metadata.boot_bin_offset =
            subtract_aligned(metadata.frts_offset, metadata.size_of_bootloader, 4096)?;
        metadata.size_of_radix3_elf = sizes.firmware_bytes;
        metadata.gsp_fw_offset =
            subtract_aligned(metadata.boot_bin_offset, sizes.firmware_bytes, 0x1_0000)?;
        metadata.non_wpr_heap_size = aligned_up(platform.non_wpr_heap_size, MB)?;
        metadata.gsp_fw_heap_offset =
            subtract_aligned(metadata.gsp_fw_offset, platform.wpr_heap_size, MB)?;
        metadata.gsp_fw_heap_size =
            (metadata.gsp_fw_offset - metadata.gsp_fw_heap_offset) & !(MB - 1);
        metadata.gsp_fw_wpr_start = metadata
            .gsp_fw_heap_offset
            .checked_sub(WPR2_META_GUARD_SIZE)
            .ok_or(LayoutError::BadLayout)?;
        metadata.non_wpr_heap_offset = metadata
            .gsp_fw_wpr_start
            .checked_sub(metadata.non_wpr_heap_size)
            .ok_or(LayoutError::BadLayout)?;
        metadata.gsp_fw_rsvd_start = metadata.non_wpr_heap_offset;
        metadata.sysmem_addr_of_radix3_elf = addresses.page_tables;
        metadata.sysmem_addr_of_bootloader = addresses.bootloader;
        let descriptor = bootloader.descriptor();
        metadata.bootloader_code_offset = u64::from(descriptor.code_offset);
        metadata.bootloader_data_offset = u64::from(descriptor.data_offset);
        metadata.bootloader_manifest_offset = u64::from(descriptor.manifest_offset);
        metadata.sysmem_addr_of_signature = addresses.signature;
        // Native source uses memdescGetSize: the signature allocation, including
        // its 256-byte rounding, rather than the unpadded ELF section length.
        metadata.size_of_signature = sizes.signature_alloc_bytes;
        metadata.sysmem_addr_of_crash_report = addresses.crash_report;
        metadata.size_of_crash_report = CRASH_REPORT_BYTES as u32;
        metadata.gsp_fw_heap_vf_partition_count = platform.vf_partition_count;
        metadata.paging_config = platform.paging_config;
        if platform.boost_clocks {
            metadata.flags = GSP_FW_WPR_META_FLAG_BOOST_CLOCKS;
        }
        metadata.magic = GSP_FW_WPR_META_MAGIC;
        metadata.revision = GSP_FW_WPR_META_REVISION;
        Ok(Self {
            metadata,
            frts,
            payload,
            bootloader,
            addresses,
            extents,
        })
    }

    pub const fn frts_region(&self) -> &AdaFrtsRegion {
        &self.frts
    }

    pub fn into_frts_region(self) -> AdaFrtsRegion {
        self.frts
    }

    pub const fn metadata(&self) -> &GspFwWprMeta {
        &self.metadata
    }

    /// Normal boot only; resume/GC6 require their own validated state/arguments.
    pub const fn normal_boot_argument(&self) -> u64 {
        self.addresses.metadata
    }

    /// Serializes precisely the metadata associated with this plan's artifacts
    /// and addresses. Caller owns destination lifetime and device synchronization.
    pub fn write_metadata(&self, output: &mut [u8]) -> Result<usize, LayoutError> {
        self.metadata
            .write_le_bytes(output)
            .ok_or(LayoutError::Truncated)
    }
    pub fn write_bootloader(&self, output: &mut [u8]) -> Result<usize, LayoutError> {
        self.bootloader.write_image(output)
    }
    /// Cross-check all supplied data extents against the handoff allocations
    /// before invoking the payload writer. Data runs must themselves describe
    /// owned, disjoint memory; this API cannot prove Windows mapping ownership.
    /// On a sink error, discard all partial output. No hardware commit occurs.
    pub fn write_payload(
        &self,
        data_runs: &[PageRun],
        scratch: &mut [u8],
        sink: &mut impl PayloadSink,
    ) -> Result<PayloadSizes, NvStatus> {
        for run in data_runs {
            if run.bytes != 0 {
                let extent = Extent::new(run.dma, run.bytes, 4096)
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                if self.extents.iter().any(|other| extent.overlaps(*other)) {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
            }
        }
        self.payload
            .write(self.addresses.page_tables, data_runs, scratch, sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frts_requires_an_exact_lossless_page_range() {
        let mut m = GspFwWprMeta::zeroed();
        m.fb_size = u64::MAX;
        m.frts_size = MB;
        for start in [4096, (1 << 40) - MB] {
            m.frts_offset = start;
            m.gsp_fw_wpr_end = start + MB;
            assert_eq!(
                AdaFrtsRegion::from_metadata(&m)
                    .unwrap()
                    .framebuffer_offset(),
                start
            );
        }
        for start in [
            0,
            1,
            4095,
            4097,
            (1 << 40) - MB + 4096,
            1 << 40,
            u64::MAX - 4095,
        ] {
            m.frts_offset = start;
            m.gsp_fw_wpr_end = start.wrapping_add(MB);
            assert!(AdaFrtsRegion::from_metadata(&m).is_err());
        }
        m.frts_offset = MB;
        m.gsp_fw_wpr_end = 2 * MB + 1;
        assert!(AdaFrtsRegion::from_metadata(&m).is_err());
        m.gsp_fw_wpr_end = 2 * MB;
        m.fb_size = 2 * MB - 1;
        assert!(AdaFrtsRegion::from_metadata(&m).is_err());
    }
}
