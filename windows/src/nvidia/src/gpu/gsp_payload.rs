// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Streaming boot-payload preparation, adapted from nvdriver's MIT-licensed
//! `gpu/gsp_transport.rs` at 5879d3b33b13a10df22b403927027ca7c19111af.
//!
//! Mirrors the public kgspCreateRadix3/signature allocation data layout. This
//! prepares bytes only; it does not allocate DMA, validate firmware authenticity
//! or protocol-version compatibility, execute firmware, or program a GPU.

use super::chip_arch::ArchFamily;
use super::gsp_boot::{GspRadix3Layout, PageRun};
use super::gsp_image::GspElfImage;
use nv_win_abi::NvStatus;

pub const SIGNATURE_ALIGNMENT: u64 = 256;
pub const CRASH_REPORT_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadSizes {
    pub firmware_bytes: u64,
    pub page_table_bytes: u64,
    pub firmware_alloc_bytes: u64,
    pub signature_bytes: u64,
    pub signature_alloc_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadBuffer {
    PageTables,
    Firmware,
    Signature,
    CrashReport,
}

/// Implementations own the destination bounds and CPU/DMA synchronization.
pub trait PayloadSink {
    fn write(&mut self, buffer: PayloadBuffer, offset: u64, bytes: &[u8]) -> Result<(), NvStatus>;
}

/// Immutable image/geometry plan; the source sections are borrowed unchanged.
#[derive(Clone, Copy, Debug)]
pub struct PayloadPlan<'a> {
    image: GspElfImage<'a>,
    layout: GspRadix3Layout,
    sizes: PayloadSizes,
}

impl<'a> PayloadPlan<'a> {
    pub fn parse(elf: &'a [u8], arch: ArchFamily, cc: bool) -> Result<Self, NvStatus> {
        let image = GspElfImage::parse(elf, arch, cc).map_err(|_| NvStatus::INVALID_DATA)?;
        Self::from_sections(image)
    }

    /// The caller supplies section bytes, not a statement of trusted firmware.
    /// Version matching and signature authentication remain separate obligations.
    pub fn from_sections(image: GspElfImage<'a>) -> Result<Self, NvStatus> {
        if image.fw_image.is_empty() || image.signature.is_empty() || image.fw_version.is_empty() {
            return Err(NvStatus::INVALID_DATA);
        }
        let layout = GspRadix3Layout::compute(image.fw_image.len() as u64)
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        let signature_bytes = image.signature.len() as u64;
        let signature_alloc_bytes = signature_bytes
            .checked_add(SIGNATURE_ALIGNMENT - 1)
            .ok_or(NvStatus::INVALID_ARGUMENT)?
            & !(SIGNATURE_ALIGNMENT - 1);
        Ok(Self {
            image,
            layout,
            sizes: PayloadSizes {
                firmware_bytes: image.fw_image.len() as u64,
                page_table_bytes: layout.pt_bytes,
                firmware_alloc_bytes: layout.num_pages * 4096,
                signature_bytes,
                signature_alloc_bytes,
            },
        })
    }

    pub const fn sizes(&self) -> PayloadSizes {
        self.sizes
    }

    pub const fn layout(&self) -> GspRadix3Layout {
        self.layout
    }

    /// Writes page tables, firmware/padding, signature/padding and a zeroed 4 KiB
    /// CrashCat buffer. The caller decides whether its hardware uses CrashCat.
    /// Page-table memory is contiguous; firmware data may occupy separate runs.
    ///
    /// Address/extent failures are rejected before the first sink call. A sink
    /// failure can leave partial output: discard all destinations on any error.
    /// Caller-provided device addresses must describe owned, disjoint memory;
    /// this serializer cannot establish IOMMU mappings or memory ownership.
    pub fn write(
        &self,
        page_table_dma: u64,
        data_runs: &[PageRun],
        scratch: &mut [u8],
        sink: &mut impl PayloadSink,
    ) -> Result<PayloadSizes, NvStatus> {
        if scratch.len() < 4096 || page_table_dma & 0xfff != 0 {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        page_table_dma
            .checked_add(self.layout.pt_bytes - 1)
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        let mut available = 0_u64;
        for run in data_runs {
            if run.dma & 0xfff != 0 || run.bytes & 0xfff != 0 {
                return Err(NvStatus::INVALID_ARGUMENT);
            }
            if run.bytes != 0 {
                run.dma
                    .checked_add(run.bytes - 1)
                    .ok_or(NvStatus::INVALID_ARGUMENT)?;
            }
            available = available
                .checked_add(run.bytes)
                .ok_or(NvStatus::INVALID_ARGUMENT)?;
        }
        if available < self.sizes.firmware_alloc_bytes {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        for level in 0..3 {
            for page in 0..self.layout.level_pages(level) {
                self.layout
                    .pte_page_paged(level, page, page_table_dma, data_runs, &mut scratch[..4096])
                    .ok_or(NvStatus::INVALID_ARGUMENT)?;
                sink.write(
                    PayloadBuffer::PageTables,
                    self.layout.level_offset(level) + page * 4096,
                    &scratch[..4096],
                )?;
            }
        }
        sink.write(PayloadBuffer::Firmware, 0, self.image.fw_image)?;
        // Prevent lowering the page clear into an implicit CRT memset.
        for word in scratch[..4096].as_chunks_mut::<8>().0 {
            *word = core::hint::black_box(0_u64).to_le_bytes();
        }
        let firmware_pad = self.sizes.firmware_alloc_bytes - self.sizes.firmware_bytes;
        if firmware_pad != 0 {
            sink.write(
                PayloadBuffer::Firmware,
                self.sizes.firmware_bytes,
                &scratch[..firmware_pad as usize],
            )?;
        }
        sink.write(PayloadBuffer::Signature, 0, self.image.signature)?;
        let signature_pad = self.sizes.signature_alloc_bytes - self.sizes.signature_bytes;
        if signature_pad != 0 {
            sink.write(
                PayloadBuffer::Signature,
                self.sizes.signature_bytes,
                &scratch[..signature_pad as usize],
            )?;
        }
        sink.write(
            PayloadBuffer::CrashReport,
            0,
            &scratch[..CRASH_REPORT_BYTES],
        )?;
        Ok(self.sizes)
    }
}
