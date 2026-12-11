// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Borrowed SEC2 Booter and RISC-V bootloader preparation. The Booter parser is
//! adapted from nvdriver's MIT ga10x_gsp.rs at 5879d3b33b13a10df22b403927027ca7c19111af.
//! Descriptor fields are checked against public NVIDIA RM_RISCV_UCODE_DESC.
//!
//! No firmware is embedded, authenticated or executed here. No MMIO/DMA/fuse
//! access occurs. Matching artifact releases, roles and hardware remain caller
//! obligations; structurally valid bytes are not proof of firmware compatibility.

use super::fwsec::HsUcode;
use super::ga10x_gsp::LayoutError as Error;
type Result<T> = core::result::Result<T, Error>;

pub const RISCV_V5_DESCRIPTOR_BYTES: usize = 84;
pub const RISCV_V6_DESCRIPTOR_BYTES: usize = 92;
pub const RISCV_V7_DESCRIPTOR_BYTES: usize = 96;
pub const RISCV_DEBUG_DESCRIPTOR_BYTES: usize = 8;

fn span(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8]> {
    bytes
        .get(offset..offset.checked_add(length).ok_or(Error::Truncated)?)
        .ok_or(Error::Truncated)
}
fn rd32(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        span(bytes, offset, 4)?
            .try_into()
            .map_err(|_| Error::Truncated)?,
    ))
}

// Retain scalar stores when this core is linked into the miniport: runtime-sized
// slice copies may otherwise introduce a CRT memcpy dependency.
fn copy(destination: &mut [u8], source: &[u8]) {
    for (dest, byte) in destination.iter_mut().zip(source) {
        *dest = core::hint::black_box(*byte);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Booter {
    pub ucode: HsUcode,
    pub data_off: u32,
    pub sigs_off: u32,
    pub ns_off: u32,
    pub ns_size: u32,
}

/// Parse the production-signature NVFW HS v2 layout used by the Linux reference.
/// This low-level parser preserves its field/error behavior; BooterPlan also
/// requires wrapper version 1 before preparing an image.
pub fn parse_booter(blob: &[u8]) -> Result<Booter> {
    if rd32(blob, 0)? != 0x10de {
        return Err(Error::BadMagic);
    }
    let hs = rd32(blob, 12)? as usize;
    let data_off = rd32(blob, 16)?;
    let data_size = rd32(blob, 20)?;
    span(blob, data_off as usize, data_size as usize)?;
    let sig_prod_off = rd32(blob, hs)?;
    let sig_prod_size = rd32(blob, hs + 4)?;
    let patch_loc = rd32(blob, rd32(blob, hs + 8)? as usize)?;
    let patch_sig = rd32(blob, rd32(blob, hs + 12)? as usize)?;
    let meta = rd32(blob, hs + 16)? as usize;
    let count = rd32(blob, rd32(blob, hs + 24)? as usize)?;
    let lh = rd32(blob, hs + 28)? as usize;
    if count == 0 || count > 16 || sig_prod_size % count != 0 {
        return Err(Error::BadLayout);
    }
    let sigs_off = sig_prod_off
        .checked_add(patch_sig)
        .ok_or(Error::Truncated)?;
    span(blob, sigs_off as usize, sig_prod_size as usize)?;
    let dmem_base_img = rd32(blob, lh + 8)?;
    let ucode = HsUcode {
        image_len: data_size,
        imem_base_img: rd32(blob, lh + 20)?,
        imem_base: 0,
        imem_size: rd32(blob, lh + 24)?,
        dmem_base_img,
        dmem_base: 0,
        dmem_size: rd32(blob, lh + 12)?,
        dmem_sign: patch_loc
            .checked_sub(dmem_base_img)
            .ok_or(Error::BadLayout)?,
        boot_addr: rd32(blob, lh + 20)?,
        fuse_ver: rd32(blob, meta)?,
        engine_id: rd32(blob, meta + 4)?,
        ucode_id: rd32(blob, meta + 8)?,
        sig_count: count,
        sig_size: sig_prod_size / count,
        sig_base_img: patch_loc,
    };
    ucode.check()?;
    let (ns_off, ns_size) = (rd32(blob, lh)?, rd32(blob, lh + 4)?);
    if u64::from(ns_off) + u64::from(ns_size) > u64::from(data_size) {
        return Err(Error::BadLayout);
    }
    Ok(Booter {
        ucode,
        data_off,
        sigs_off,
        ns_off,
        ns_size,
    })
}

/// Immutable source and selected existing production signature. The fuse value
/// is supplied explicitly; no fuse access or anti-rollback bypass is performed.
#[derive(Clone, Copy, Debug)]
pub struct BooterPlan<'a> {
    image: &'a [u8],
    signature: &'a [u8],
    layout: Booter,
    signature_index: u32,
}
impl<'a> BooterPlan<'a> {
    pub fn from_blob(blob: &'a [u8], fuse: u32) -> Result<Self> {
        let layout = parse_booter(blob)?;
        if rd32(blob, 4)? != 1 {
            return Err(Error::Unsupported);
        }
        let signature_index = layout.ucode.signature_index(fuse)?;
        let offset = signature_index
            .checked_mul(layout.ucode.sig_size)
            .and_then(|n| layout.sigs_off.checked_add(n))
            .ok_or(Error::Truncated)?;
        Ok(Self {
            image: span(
                blob,
                layout.data_off as usize,
                layout.ucode.image_len as usize,
            )?,
            signature: span(blob, offset as usize, layout.ucode.sig_size as usize)?,
            layout,
            signature_index,
        })
    }
    pub const fn layout(&self) -> Booter {
        self.layout
    }
    pub const fn signature_index(&self) -> u32 {
        self.signature_index
    }
    /// Bounds are checked before writing; bytes after image_len remain untouched.
    pub fn write_image(&self, output: &mut [u8]) -> Result<usize> {
        let length = self.image.len();
        if output.len() < length {
            return Err(Error::Truncated);
        }
        copy(&mut output[..length], self.image);
        let start = self.layout.ucode.sig_base_img as usize;
        copy(
            &mut output[start..start + self.signature.len()],
            self.signature,
        );
        Ok(length)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Monitor ranges consumed by the boot preparation path, not the entire public
/// descriptor. Flexible debug-buffer offsets refer to TCM, not file extents.
pub struct RiscvDescriptor {
    pub version: u32,
    pub app_version: u32,
    pub manifest_offset: u32,
    pub manifest_size: u32,
    pub data_offset: u32,
    pub data_size: u32,
    pub code_offset: u32,
    pub code_size: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct RiscvBootImage<'a> {
    image: &'a [u8],
    descriptor: RiscvDescriptor,
    allocation_bytes: usize,
}
impl<'a> RiscvBootImage<'a> {
    /// Accepts the explicit NVIDIA image/descriptor pair. Versions 5-7 support
    /// the Ada-relevant prefix. Older/raw formats require a separate backend;
    /// they are not assigned guessed zero offsets.
    pub fn from_parts(image: &'a [u8], descriptor: &[u8]) -> Result<Self> {
        if image.is_empty() {
            return Err(Error::BadLayout);
        }
        let version = rd32(descriptor, 0)?;
        let minimum = match version {
            5 => RISCV_V5_DESCRIPTOR_BYTES,
            6 => RISCV_V6_DESCRIPTOR_BYTES,
            7 => RISCV_V7_DESCRIPTOR_BYTES,
            _ => return Err(Error::Unsupported),
        };
        span(descriptor, 0, minimum)?;
        if version == 7 {
            let count = rd32(descriptor, 92)? as usize;
            let bytes = count
                .checked_mul(RISCV_DEBUG_DESCRIPTOR_BYTES)
                .ok_or(Error::Truncated)?;
            span(descriptor, RISCV_V7_DESCRIPTOR_BYTES, bytes)?;
        }
        let parsed = RiscvDescriptor {
            version,
            app_version: rd32(descriptor, 28)?,
            manifest_offset: rd32(descriptor, 32)?,
            manifest_size: rd32(descriptor, 36)?,
            data_offset: rd32(descriptor, 40)?,
            data_size: rd32(descriptor, 44)?,
            code_offset: rd32(descriptor, 48)?,
            code_size: rd32(descriptor, 52)?,
        };
        for (offset, size) in [
            (parsed.manifest_offset, parsed.manifest_size),
            (parsed.data_offset, parsed.data_size),
            (parsed.code_offset, parsed.code_size),
        ] {
            if offset as usize >= image.len() {
                return Err(Error::BadLayout);
            }
            span(image, offset as usize, size as usize).map_err(|_| Error::BadLayout)?;
        }
        let allocation_bytes = image.len().checked_add(4095).ok_or(Error::BadLayout)? & !4095;
        Ok(Self {
            image,
            descriptor: parsed,
            allocation_bytes,
        })
    }
    /// Parse a version-1 NVFW wrapper. Declared rounded bin_size is not treated as
    /// file length: actual descriptor/image extents are bounded against the slice.
    pub fn from_wrapper(blob: &'a [u8]) -> Result<Self> {
        if rd32(blob, 0)? != 0x10de {
            return Err(Error::BadMagic);
        }
        if rd32(blob, 4)? != 1 {
            return Err(Error::Unsupported);
        }
        let header = rd32(blob, 12)? as usize;
        let data = rd32(blob, 16)? as usize;
        let length = rd32(blob, 20)? as usize;
        if header < 24 || data < header {
            return Err(Error::BadLayout);
        }
        let descriptor = span(blob, header, data - header)?;
        Self::from_parts(span(blob, data, length)?, descriptor)
    }
    pub const fn descriptor(&self) -> RiscvDescriptor {
        self.descriptor
    }
    pub const fn image(&self) -> &'a [u8] {
        self.image
    }
    pub const fn allocation_bytes(&self) -> usize {
        self.allocation_bytes
    }
    /// Copies original bytes, clears only allocation padding, and preserves the
    /// remainder of the destination. No descriptor or signed source is modified.
    pub fn write_image(&self, output: &mut [u8]) -> Result<usize> {
        if output.len() < self.allocation_bytes {
            return Err(Error::Truncated);
        }
        copy(&mut output[..self.image.len()], self.image);
        for byte in &mut output[self.image.len()..self.allocation_bytes] {
            *byte = core::hint::black_box(0);
        }
        Ok(self.allocation_bytes)
    }
}
