// SPDX-License-Identifier: MIT
// Copyright (c) 2021-2025 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Checked GA102+/Ada Falcon HS DMA planning and command sequence.
//! Derived from NVIDIA open modules f6913565, kernel_gsp_falcon_ga102.c.
//! Native startup does not call this module. Reset, signature preparation, cache
//! publication, execution context, mapping lifetime and DMA quiescence are caller
//! obligations. Successful transfer does not authenticate or launch firmware.

use super::fwsec::HsUcode;
use nv_win_abi::NvStatus;

pub const DMA_BASE: u32 = 0x110;
pub const DMA_MEMORY_OFFSET: u32 = 0x114;
pub const DMA_COMMAND: u32 = 0x118;
pub const DMA_SOURCE_OFFSET: u32 = 0x11c;
pub const DMA_BASE_HIGH: u32 = 0x128;
pub const DMA_FULL: u32 = 1;
pub const DMA_IDLE: u32 = 2;
pub const DMA_IMEM_COMMAND: u32 = 0x614;
pub const DMA_DMEM_COMMAND: u32 = 0x600;
const ADDRESS_LIMIT: u64 = 1 << 49;
const DESTINATION_LIMIT: u64 = 1 << 24;

/// Fallible, ordered hardware boundary. Native implementations must validate the
/// mapping and propagate errors; an inaccessible read must not become a ready bit.
/// Callers must use the correct Falcon aperture and exclusive engine ownership.
pub trait FalconDmaIo {
    fn read32(&mut self, register: u32) -> Result<u32, NvStatus>;
    fn write32(&mut self, register: u32, value: u32) -> Result<(), NvStatus>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaTransfer {
    source_base: u64,
    destination: u32,
    source_offset: u32,
    bytes: u32,
    command: u32,
}
impl DmaTransfer {
    fn new(
        source_base: u64,
        destination: u32,
        source_offset: u32,
        bytes: u32,
        command: u32,
    ) -> Result<Self, NvStatus> {
        let end = |base: u64, bytes: u64, limit: u64| {
            base.checked_add(bytes).is_some_and(|end| end <= limit)
        };
        if bytes == 0
            || (source_base | u64::from(destination | source_offset | bytes)) & 255 != 0
            || source_base >= ADDRESS_LIMIT
            || !end(u64::from(destination), u64::from(bytes), DESTINATION_LIMIT)
            || !end(u64::from(source_offset), u64::from(bytes), 1 << 32)
            || source_base
                .checked_add(u64::from(source_offset))
                .is_none_or(|base| !end(base, u64::from(bytes), ADDRESS_LIMIT))
        {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        Ok(Self {
            source_base,
            destination,
            source_offset,
            bytes,
            command,
        })
    }
    pub const fn source_base(&self) -> u64 {
        self.source_base
    }
    pub const fn destination(&self) -> u32 {
        self.destination
    }
    pub const fn source_offset(&self) -> u32 {
        self.source_offset
    }
    pub const fn bytes(&self) -> u32 {
        self.bytes
    }
    pub const fn command(&self) -> u32 {
        self.command
    }

    /// Implements s_dmaTransfer_GA102: wait for queue space before changing base,
    /// then before each command; finally wait for IDLE. No reset or CPU start.
    /// `max_reads` bounds each polling phase, not elapsed microseconds. A native
    /// caller must additionally enforce its platform's time/IRQL policy.
    #[inline(never)]
    pub fn execute(
        &self,
        io: &mut impl FalconDmaIo,
        falcon_base: u32,
        max_reads: u32,
    ) -> Result<(), NvStatus> {
        if max_reads == 0
            || falcon_base & 3 != 0
            || falcon_base.checked_add(DMA_BASE_HIGH).is_none()
        {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        poll(io, falcon_base + DMA_COMMAND, DMA_FULL, 0, max_reads)?;
        io.write32(falcon_base + DMA_BASE, (self.source_base >> 8) as u32)?;
        io.write32(
            falcon_base + DMA_BASE_HIGH,
            ((self.source_base >> 40) & 0x1ff) as u32,
        )?;
        // The checked final extents permit the last block at the register limit
        // without overflowing a u32 when computing an unused next block.
        for block in 0..self.bytes / 256 {
            let offset = block * 256;
            poll(io, falcon_base + DMA_COMMAND, DMA_FULL, 0, max_reads)?;
            io.write32(falcon_base + DMA_MEMORY_OFFSET, self.destination + offset)?;
            io.write32(falcon_base + DMA_SOURCE_OFFSET, self.source_offset + offset)?;
            io.write32(falcon_base + DMA_COMMAND, self.command)?;
        }
        poll(io, falcon_base + DMA_COMMAND, DMA_IDLE, DMA_IDLE, max_reads)
    }
}

/// Instruction and untagged data transfer geometry for the current HS formats.
/// In these formats boot_addr is IMEM VA; physical IMEM placement is separate.
/// DMEM VA is invalid (no SET_DMTAG), matching the published V3/Booter loaders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsDmaPlan {
    imem: DmaTransfer,
    dmem: DmaTransfer,
}
impl HsDmaPlan {
    /// `image_dma` describes one owned contiguous *device-logical* image, already
    /// populated with its selected signature. Parsing/this plan cannot prove
    /// ownership, matching releases, authentication or CPU/DMA coherency.
    pub fn new(ucode: &HsUcode, image_dma: u64, owned_bytes: usize) -> Result<Self, NvStatus> {
        ucode.check().map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        if owned_bytes < ucode.image_len as usize
            || image_dma & 255 != 0
            || image_dma
                .checked_add(u64::from(ucode.image_len))
                .is_none_or(|end| end > ADDRESS_LIMIT)
        {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let code = image_dma
            .checked_add(u64::from(ucode.imem_base_img))
            .and_then(|address| address.checked_sub(u64::from(ucode.boot_addr)))
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        let data = image_dma
            .checked_add(u64::from(ucode.dmem_base_img))
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        Ok(Self {
            imem: DmaTransfer::new(
                code,
                ucode.imem_base,
                ucode.boot_addr,
                ucode.imem_size,
                DMA_IMEM_COMMAND,
            )?,
            dmem: DmaTransfer::new(data, ucode.dmem_base, 0, ucode.dmem_size, DMA_DMEM_COMMAND)?,
        })
    }
    pub const fn imem(&self) -> &DmaTransfer {
        &self.imem
    }
    pub const fn dmem(&self) -> &DmaTransfer {
        &self.dmem
    }
}

fn poll(
    io: &mut impl FalconDmaIo,
    register: u32,
    mask: u32,
    value: u32,
    max_reads: u32,
) -> Result<(), NvStatus> {
    for _ in 0..max_reads {
        if io.read32(register)? & mask == value {
            return Ok(());
        }
    }
    Err(NvStatus::TIMEOUT)
}
