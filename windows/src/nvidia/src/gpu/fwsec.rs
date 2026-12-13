// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
//! Pure firmware-security preparation ported from nvdriver's MIT-licensed
//! `gpu/ga10x_gsp.rs` at 5879d3b33b13a10df22b403927027ca7c19111af.
//!
//! VBIOS FWSEC discovery, V2/V3 descriptor validation and bounded DMEM command
//! preparation. No MMIO, DMA allocation, firmware execution or signature bypass.
//! See analysis/fwsec-port.md for reference evidence and verification limits.

use super::ga10x_gsp::{align_up, LayoutError as Error};
type Result<T> = core::result::Result<T, Error>;

fn rd8(b: &[u8], off: usize) -> Result<u8> {
    b.get(off).copied().ok_or(Error::Truncated)
}

fn rd16(b: &[u8], off: usize) -> Result<u16> {
    let end = off.checked_add(2).ok_or(Error::Truncated)?;
    let s = b.get(off..end).ok_or(Error::Truncated)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn rd32(b: &[u8], off: usize) -> Result<u32> {
    let end = off.checked_add(4).ok_or(Error::Truncated)?;
    let s = b.get(off..end).ok_or(Error::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn wr32(b: &mut [u8], off: usize, v: u32) -> Result<()> {
    let end = off.checked_add(4).ok_or(Error::Truncated)?;
    let s = b.get_mut(off..end).ok_or(Error::Truncated)?;
    let v = v.to_le_bytes();
    s[0] = v[0];
    s[1] = v[1];
    s[2] = v[2];
    s[3] = v[3];
    Ok(())
}

fn wr64(b: &mut [u8], off: usize, v: u64) -> Result<()> {
    wr32(b, off, v as u32)?;
    wr32(
        b,
        off.checked_add(4).ok_or(Error::Truncated)?,
        (v >> 32) as u32,
    )
}

/// `b[off..off + len]`, or [`Error::Truncated`].
fn span(b: &[u8], off: usize, len: usize) -> Result<&[u8]> {
    b.get(off..off.checked_add(len).ok_or(Error::Truncated)?)
        .ok_or(Error::Truncated)
}

fn span_mut(b: &mut [u8], off: usize, len: usize) -> Result<&mut [u8]> {
    b.get_mut(off..off.checked_add(len).ok_or(Error::Truncated)?)
        .ok_or(Error::Truncated)
}

/// Byte loops instead of `copy_from_slice` / `fill` with run-time lengths: those lower to `memcpy` / `memset` calls,
/// which the kernel-module gate refuses.
fn zero(dst: &mut [u8]) {
    for d in dst.iter_mut() {
        *d = core::hint::black_box(0);
    }
}

// ---- VBIOS: where FWSEC is ----

/// The FWSEC descriptor's place in the VBIOS read through the PROM window (nouveau `nvbios` + `nvkm_gsp_fwsec`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VbiosFwsec {
    /// Size of PCI image 0; addresses past it are in the expansion image (type 0xe0).
    pub image0_size: u32,
    /// Offset of the first type-0xe0 image in the ROM, 0 = none.
    pub imaged_addr: u32,
    /// Offset of `FALCON_UCODE_DESC_V3` of FWSEC (application 0x85 of the falcon ucode table), raw ROM offset.
    pub desc: u32,
}

impl VbiosFwsec {
    /// A VBIOS address as the BIT tables give it, as a ROM offset (nouveau `nvbios_addr`).
    pub fn translate(&self, a: u32) -> u32 {
        if a >= self.image0_size && self.imaged_addr != 0 {
            (a - self.image0_size).saturating_add(self.imaged_addr)
        } else {
            a
        }
    }

    fn rd8(&self, rom: &[u8], a: u32) -> Result<u8> {
        rd8(rom, self.translate(a) as usize)
    }

    fn rd16(&self, rom: &[u8], a: u32) -> Result<u16> {
        Ok(u16::from(self.rd8(rom, a)?) | u16::from(self.rd8(rom, a.wrapping_add(1))?) << 8)
    }

    fn rd32(&self, rom: &[u8], a: u32) -> Result<u32> {
        Ok(u32::from(self.rd16(rom, a)?) | u32::from(self.rd16(rom, a.wrapping_add(2))?) << 16)
    }
}

const ROM_SIG: u16 = 0xaa55;
const NPDE: u32 = 0x4544_504e;
/// `FALCON_UCODE_ENTRY_APPID_FIRMWARE_SEC_LIC` and `_FWSEC_PROD`: the production entries
/// `s_vbiosParseFwsecUcodeDescFromBit` accepts.
const FALCON_APP_FWSEC: [u8; 2] = [0x05, 0x85];

/// Walks the PCI images, finds the BIT table, its falcon-ucode table (`'p'` version 2) and FWSEC's descriptor in
/// it. A truncated image record ends the image walk; the BIT entries and the falcon table entries are each checked
/// to fit before they are read.
pub fn find_fwsec(rom: &[u8]) -> Result<VbiosFwsec> {
    find_fwsec_inner(rom, None)
}

/// Like [`find_fwsec`], but filters BIT FWSEC entries to V2 (`want_v2 = true`, Turing) or V3
/// (`want_v2 = false`, Ampere/Ada+) so a GA10x VBIOS carrying both descriptors never selects V2.
pub fn find_fwsec_for_arch(rom: &[u8], want_v2: bool) -> Result<VbiosFwsec> {
    find_fwsec_inner(rom, Some(want_v2))
}

fn find_fwsec_inner(rom: &[u8], want_v2: Option<bool>) -> Result<VbiosFwsec> {
    if rd16(rom, 0)? != ROM_SIG {
        return Err(Error::BadMagic);
    }
    let mut v = VbiosFwsec::default();
    let mut b = 0usize;
    for i in 0..16 {
        let Ok(sig) = rd16(rom, b) else { break };
        if sig != 0xaa55 && sig != 0xbb77 && sig != 0x4e56 {
            break;
        }
        let image = (|| -> Result<(u32, u8, bool)> {
            let p = b
                .checked_add(usize::from(rd16(
                    rom,
                    b.checked_add(0x18).ok_or(Error::Truncated)?,
                )?))
                .ok_or(Error::Truncated)?;
            let mut size =
                u32::from(rd16(rom, p.checked_add(0x10).ok_or(Error::Truncated)?)?) * 512;
            let kind = rd8(rom, p.checked_add(0x14).ok_or(Error::Truncated)?)?;
            let mut last = rd8(rom, p.checked_add(0x15).ok_or(Error::Truncated)?)? & 0x80 != 0;
            let n = p
                .checked_add(usize::from(rd16(
                    rom,
                    p.checked_add(0xa).ok_or(Error::Truncated)?,
                )?))
                .and_then(|v| v.checked_add(0xf))
                .ok_or(Error::Truncated)?
                & !0xf;
            if kind != 0x70 && rd32(rom, n).ok() == Some(NPDE) {
                size = u32::from(rd16(rom, n.checked_add(8).ok_or(Error::Truncated)?)?) * 512;
                last = rd8(rom, n.checked_add(0xa).ok_or(Error::Truncated)?)? & 0x80 != 0;
            }
            Ok((size, kind, last))
        })();
        let Ok((size, kind, last)) = image else { break };
        if i == 0 {
            v.image0_size = size;
        } else if kind == 0xe0 && v.imaged_addr == 0 {
            v.imaged_addr = b as u32;
        }
        if last || size == 0 {
            break;
        }
        b = match b.checked_add(size as usize) {
            Some(n) if n < rom.len() => n,
            _ => break,
        };
    }
    // BIT: 0xff 0xb8 "BIT"
    let bit = rom
        .windows(5)
        .position(|w| w[0] == 0xff && w[1] == 0xb8 && w[2] == b'B' && w[3] == b'I' && w[4] == b'T')
        .ok_or(Error::NotFound)?;
    let entry_len = usize::from(rd8(rom, bit.checked_add(9).ok_or(Error::Truncated)?)?);
    let entries = usize::from(rd8(rom, bit.checked_add(10).ok_or(Error::Truncated)?)?);
    if entry_len < 6 {
        return Err(Error::Unsupported);
    }
    let mut table = 0u32;
    for i in 0..entries {
        let e = i
            .checked_mul(entry_len)
            .and_then(|d| bit.checked_add(12)?.checked_add(d))
            .ok_or(Error::Truncated)?;
        let ent = span(rom, e, 6)?;
        if ent[0] == b'p' && ent[1] == 2 && rd16(ent, 2)? >= 4 {
            table = v.rd32(rom, u32::from(rd16(ent, 4)?))?;
        }
    }
    if table == 0 {
        return Err(Error::NotFound);
    }
    let header = u32::from(v.rd8(rom, table.checked_add(1).ok_or(Error::Truncated)?)?);
    let len = u32::from(v.rd8(rom, table.checked_add(2).ok_or(Error::Truncated)?)?);
    let count = u32::from(v.rd8(rom, table.checked_add(3).ok_or(Error::Truncated)?)?);
    if len < 6 {
        return Err(Error::Unsupported);
    }
    for i in 0..count {
        let e = i
            .checked_mul(len)
            .and_then(|d| table.checked_add(header)?.checked_add(d))
            .ok_or(Error::Truncated)?;
        if !FALCON_APP_FWSEC.contains(&v.rd8(rom, e)?) {
            continue;
        }
        // s_vbiosParseFwsecUcodeDescFromBit: an entry whose fixed descriptor is unreadable, unversioned, or not a V2
        // of at least 60 bytes or a V3 of at least 44 is skipped
        let data = v.rd32(rom, e.checked_add(2).ok_or(Error::Truncated)?)?;
        let desc = v.translate(data);
        let Ok(hdr) = rd32(rom, desc as usize) else {
            continue;
        };
        let fixed = match ((hdr >> 8) & 0xff, hdr >> 16, want_v2) {
            (2, 60.., None | Some(true)) => 60,
            (3, 44.., None | Some(false)) => 44,
            _ => continue,
        };
        if hdr & 1 != 0 && span(rom, desc as usize, fixed).is_ok() {
            v.desc = desc;
            return Ok(v);
        }
    }
    Err(Error::NotFound)
}

// ---- heavy-secure ucode (FWSEC from the VBIOS, the Booters) ----

/// How one heavy-secure ucode loads and boots on a GA10x falcon (nouveau `nvkm_falcon_fw`): an image in system
/// memory, IMEM / DMEM ranges of it, where the chosen signature goes, the BROM parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HsUcode {
    /// Bytes of the image buffer (IMEM + DMEM, DMEM padded to 256).
    pub image_len: u32,
    pub imem_base_img: u32,
    pub imem_base: u32,
    pub imem_size: u32,
    pub dmem_base_img: u32,
    pub dmem_base: u32,
    pub dmem_size: u32,
    /// `NV_PFALCON2_FALCON_BROM_PARAADDR(0)`: DMEM offset of the signature.
    pub dmem_sign: u32,
    /// IMEM virtual base / BOOTVEC, distinct from its physical destination.
    pub boot_addr: u32,
    pub fuse_ver: u32,
    pub engine_id: u32,
    pub ucode_id: u32,
    pub sig_count: u32,
    pub sig_size: u32,
    /// Where in the image the chosen signature is written.
    pub sig_base_img: u32,
}

impl HsUcode {
    pub(crate) fn check(&self) -> Result<()> {
        let img = u64::from(self.image_len);
        let imem_end = u64::from(self.imem_base_img) + u64::from(self.imem_size);
        let dmem_end = u64::from(self.dmem_base_img) + u64::from(self.dmem_size);
        let sig_end = u64::from(self.sig_base_img) + u64::from(self.sig_size);
        if self.imem_size == 0
            || self.dmem_size == 0
            || self.imem_size & 0xff != 0
            || self.dmem_size & 0xff != 0
            || imem_end > img
            || dmem_end > img
            || sig_end > img
            || self.sig_count == 0
            || self.sig_size == 0
        {
            return Err(Error::BadLayout);
        }
        Ok(())
    }

    /// The fuse register whose value picks the signature (nouveau `ga100_flcn_fw_signature` /
    /// `ga102_gsp_fwsec_signature`): `NV_FUSE_OPT_FPF_*_UCODE<ucode_id>_VERSION`.
    pub fn fuse_register(&self) -> Result<u32> {
        let id = self.ucode_id.checked_sub(1).ok_or(Error::BadLayout)?;
        if id >= 16 {
            return Err(Error::BadLayout);
        }
        if self.engine_id & 0x400 != 0 {
            Ok(0x8241c0 + id * 4) // GSP
        } else if self.engine_id & 0x1 != 0 {
            Ok(0x824140 + id * 4) // SEC2
        } else if self.engine_id & 0x4 != 0 {
            Ok(0x824100 + id * 4) // NVDEC
        } else {
            Err(Error::Unsupported)
        }
    }

    /// The index of the signature to patch in, from the fuse register's value.
    pub fn signature_index(&self, fuse: u32) -> Result<u32> {
        if self.sig_count == 0 {
            return Err(Error::NotFound);
        }
        let fls = |x: u32| 32 - x.leading_zeros();
        if self.engine_id & 0x400 != 0 {
            // FWSEC: the signature versions form a bit set; the fuse's highest set bit + 1 selects one of them
            let mut regv = 1u32.checked_shl(fls(fuse)).unwrap_or(0);
            let mut sigv = self.fuse_ver;
            if regv & sigv == 0 {
                return Err(Error::NotFound);
            }
            let mut idx = 0u32;
            while regv & sigv & 1 == 0 {
                idx += sigv & 1;
                regv >>= 1;
                sigv >>= 1;
            }
            return if idx < self.sig_count {
                Ok(idx)
            } else {
                Err(Error::NotFound)
            };
        }
        let idx = if fuse != 0 {
            self.fuse_ver
                .checked_sub(fls(fuse))
                .ok_or(Error::NotFound)?
        } else {
            self.sig_count - 1
        };
        if idx < self.sig_count {
            Ok(idx)
        } else {
            Err(Error::NotFound)
        }
    }
}

/// FWSEC in the VBIOS (`FALCON_UCODE_DESC_V3`): its layout and where image, signatures and DMEM interface are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fwsec {
    pub ucode: HsUcode,
    /// ROM offset and length of IMEM + DMEM as stored (DMEM unpadded).
    pub rom_image: u32,
    pub rom_image_len: u32,
    /// ROM offset of the signatures (`sig_count` x 384 bytes).
    pub rom_sigs: u32,
    /// DMEM offset of the application interface table.
    pub interface: u32,
}

pub const FWSEC_SIG_BYTES: u32 = 96 * 4;
pub const FWSEC_V3_IMEM_VIRTUAL_OFFSET: usize = 24;
pub const FWSEC_CMD_FRTS: u32 = 0x15;
pub const FWSEC_CMD_SB: u32 = 0x19;

pub fn parse_fwsec(rom: &[u8], v: &VbiosFwsec) -> Result<Fwsec> {
    let d = v.desc as usize;
    let hdr = rd32(rom, d)?;
    let size = hdr >> 16;
    if hdr & 1 == 0 || (hdr >> 8) & 0xff != 3 || size < 0x2c {
        return Err(Error::Unsupported);
    }
    let pkc = rd32(rom, d + 8)?;
    let interface = rd32(rom, d + 12)?;
    let imem_phys = rd32(rom, d + 16)?;
    let imem_load = rd32(rom, d + 20)?;
    let dmem_phys = rd32(rom, d + 28)?;
    let dmem_load = rd32(rom, d + 32)?;
    let engine_id = u32::from(rd16(rom, d + 36)?);
    let ucode_id = u32::from(rd8(rom, d + 38)?);
    let sig_count = u32::from(rd8(rom, d + 39)?);
    let fuse_ver = u32::from(rd16(rom, d + 40)?);
    let rom_sigs = v.desc.checked_add(0x2c).ok_or(Error::Truncated)?;
    span(
        rom,
        rom_sigs as usize,
        (sig_count * FWSEC_SIG_BYTES) as usize,
    )?;
    let rom_image = v.desc.checked_add(size).ok_or(Error::Truncated)?;
    let rom_image_len = imem_load.checked_add(dmem_load).ok_or(Error::Truncated)?;
    span(rom, rom_image as usize, rom_image_len as usize)?;
    let dmem_size = align_up(u64::from(dmem_load), 256) as u32;
    let ucode = HsUcode {
        image_len: imem_load.checked_add(dmem_size).ok_or(Error::BadLayout)?,
        imem_base_img: 0,
        imem_base: imem_phys,
        imem_size: imem_load,
        dmem_base_img: imem_load,
        dmem_base: dmem_phys,
        dmem_size,
        dmem_sign: pkc,
        boot_addr: rd32(rom, d + FWSEC_V3_IMEM_VIRTUAL_OFFSET)?,
        fuse_ver,
        engine_id,
        ucode_id,
        sig_count,
        sig_size: FWSEC_SIG_BYTES,
        sig_base_img: imem_load.checked_add(pkc).ok_or(Error::BadLayout)?,
    };
    ucode.check()?;
    if u64::from(interface) >= u64::from(dmem_load) {
        return Err(Error::BadLayout);
    }
    Ok(Fwsec {
        ucode,
        rom_image,
        rom_image_len,
        rom_sigs,
        interface,
    })
}

/// FWSEC operations accepted by NVIDIA's `kvbiosPrepareFwsecCmd_TU102`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwsecCommand {
    Frts { framebuffer_offset: u64 },
    RestoreBootState,
}

/// A borrowed, validated V3 FWSEC image plan. It owns no DMA or MMIO resources.
/// Signature selection uses the caller's fuse reading; authenticity is still
/// enforced by the GPU's boot ROM when a future hardware loader executes it.
#[derive(Debug)]
pub struct FwsecV3Plan<'a> {
    rom: &'a [u8],
    firmware: Fwsec,
    signature_index: u32,
    signature_offset: usize,
    command: u32,
    frts_addr: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedFwsec {
    pub used_bytes: usize,
    /// Offset within DMEM, not within the combined IMEM/DMEM image.
    pub command_offset: u32,
    pub signature_index: u32,
    pub ucode: HsUcode,
}

impl<'a> FwsecV3Plan<'a> {
    /// Locate the Ampere/Ada V3 descriptor and select a supplied signature.
    /// The supplied ROM remains borrowed so it cannot change after validation.
    pub fn from_vbios(rom: &'a [u8], fuse: u32, command: FwsecCommand) -> Result<Self> {
        let (command, frts_addr) = match command {
            FwsecCommand::Frts {
                framebuffer_offset: 0,
            } => return Err(Error::BadLayout),
            FwsecCommand::Frts { framebuffer_offset } => (FWSEC_CMD_FRTS, framebuffer_offset),
            FwsecCommand::RestoreBootState => (FWSEC_CMD_SB, 0),
        };
        let vbios = find_fwsec_for_arch(rom, false)?;
        let firmware = parse_fwsec(rom, &vbios)?;
        firmware.ucode.fuse_register()?;
        let signature_index = firmware.ucode.signature_index(fuse)?;
        let offset = signature_index
            .checked_mul(firmware.ucode.sig_size)
            .ok_or(Error::Truncated)?;
        let signature_end = offset
            .checked_add(firmware.ucode.sig_size)
            .ok_or(Error::Truncated)?;
        // A signature must lie in the descriptor's signature array, not just
        // somewhere in the ROM. The native prepare function checks this too.
        let desc_bytes = rd32(rom, vbios.desc as usize)? >> 16;
        if signature_end > desc_bytes.checked_sub(44).ok_or(Error::BadLayout)? {
            return Err(Error::Truncated);
        }
        let signature_offset = firmware
            .rom_sigs
            .checked_add(offset)
            .ok_or(Error::Truncated)? as usize;
        span(rom, signature_offset, firmware.ucode.sig_size as usize)?;
        Ok(Self {
            rom,
            firmware,
            signature_index,
            signature_offset,
            command,
            frts_addr,
        })
    }

    pub const fn required_image_bytes(&self) -> usize {
        self.firmware.ucode.image_len as usize
    }

    /// Materialize a system-memory image for a future loader. This never starts
    /// firmware. On error the caller must discard the output; the DMEM patcher
    /// preserves the reference driver's ordering of writes before some checks.
    pub fn write_image(&self, output: &mut [u8]) -> Result<PreparedFwsec> {
        let image = span(
            self.rom,
            self.firmware.rom_image as usize,
            self.firmware.rom_image_len as usize,
        )?;
        let signature = span(
            self.rom,
            self.signature_offset,
            self.firmware.ucode.sig_size as usize,
        )?;
        let raw_dmem = image
            .get(self.firmware.ucode.dmem_base_img as usize..)
            .ok_or(Error::Truncated)?;
        validate_v3_patches(raw_dmem, &self.firmware, self.command)?;
        let output = span_mut(output, 0, self.required_image_bytes())?;
        zero(output);
        for (dest, source) in output.iter_mut().zip(image.iter()) {
            *dest = core::hint::black_box(*source);
        }
        let dmem_start = self.firmware.ucode.dmem_base_img as usize;
        // Bounds for the native command patch are the unpadded DMEM size.
        let dmem_end = self.firmware.rom_image_len as usize;
        let command_offset = patch_fwsec_dmem(
            output
                .get_mut(dmem_start..dmem_end)
                .ok_or(Error::Truncated)?,
            self.firmware.interface,
            self.command,
            self.frts_addr,
        )?;
        let destination = span_mut(
            output,
            self.firmware.ucode.sig_base_img as usize,
            signature.len(),
        )?;
        for (dest, source) in destination.iter_mut().zip(signature.iter()) {
            *dest = core::hint::black_box(*source);
        }
        Ok(PreparedFwsec {
            used_bytes: self.required_image_bytes(),
            command_offset,
            signature_index: self.signature_index,
            ucode: self.firmware.ucode,
        })
    }
}

/// FWSEC in a Turing VBIOS (`FALCON_UCODE_DESC_V2`), loaded by the generic falcon bootloader from a code and a data
/// buffer in system memory (`s_vbiosFillFlcnUcodeFromDescV2`, `kernel_gsp_fwsec.c`). The ROM holds the IMEM image right
/// after the descriptor and the DMEM image `DMEMOffset` bytes into it; the signatures are already in the image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecV2 {
    /// ROM offsets of the IMEM and DMEM images.
    pub rom_code: u32,
    pub rom_data: u32,
    pub imem_size: u32,
    pub imem_ns_pa: u32,
    pub imem_ns_size: u32,
    pub imem_sec_pa: u32,
    pub imem_sec_size: u32,
    pub dmem_pa: u32,
    pub dmem_size: u32,
    /// DMEM offset of the application interface table.
    pub interface: u32,
}

impl FwsecV2 {
    /// Bytes of the code buffer; the data buffer starts here (both 256-byte aligned).
    pub const fn code_bytes(&self) -> u32 {
        align_up(self.imem_size as u64, 256) as u32
    }

    pub const fn data_bytes(&self) -> u32 {
        align_up(self.dmem_size as u64, 256) as u32
    }
}

/// `s_vbiosParseFwsecUcodeDescFromBit` (V2 branch) and `s_vbiosFillFlcnUcodeFromDescV2`, with their range checks.
pub fn parse_fwsec_v2(rom: &[u8], v: &VbiosFwsec) -> Result<FwsecV2> {
    let d = v.desc as usize;
    let hdr = rd32(rom, d)?;
    let size = hdr >> 16;
    if hdr & 1 == 0 || (hdr >> 8) & 0xff != 2 || size < 60 {
        return Err(Error::Unsupported);
    }
    let f = |o: usize| rd32(rom, d + o);
    let (interface, imem_phys, imem_load, imem_virt) = (f(16)?, f(20)?, f(24)?, f(28)?);
    let (imem_sec_base, imem_sec_size, dmem_off, dmem_phys, dmem_load) =
        (f(32)?, f(36)?, f(40)?, f(44)?, f(48)?);
    let rom_code = v.desc.checked_add(size).ok_or(Error::Truncated)?;
    let rom_data = rom_code.checked_add(dmem_off).ok_or(Error::Truncated)?;
    span(rom, rom_code as usize, imem_load as usize)?;
    span(rom, rom_data as usize, dmem_load as usize)?;
    let fw = FwsecV2 {
        rom_code,
        rom_data,
        imem_size: imem_load,
        imem_ns_pa: imem_phys,
        imem_ns_size: imem_load
            .checked_sub(imem_sec_size)
            .ok_or(Error::BadLayout)?,
        imem_sec_pa: imem_sec_base
            .checked_sub(imem_virt)
            .and_then(|o| o.checked_add(imem_phys))
            .ok_or(Error::BadLayout)?,
        imem_sec_size: align_up(u64::from(imem_sec_size), 256) as u32,
        dmem_pa: dmem_phys,
        dmem_size: dmem_load,
        interface,
    };
    let fits = |pa: u32, len: u32, room: u32| {
        u64::from(pa) + u64::from(len) <= u64::from(room) && pa < room
    };
    if !fits(fw.imem_ns_pa, fw.imem_size, fw.code_bytes())
        || !fits(fw.imem_sec_pa, fw.imem_sec_size, fw.code_bytes())
        || !fits(fw.dmem_pa, fw.dmem_size, fw.data_bytes())
        || interface >= dmem_load
    {
        return Err(Error::BadLayout);
    }
    Ok(fw)
}

/// `RM_FLCN_BL_DMEM_DESC` (`rmflcnbl.h`): what the generic bootloader loads.
pub const BL_DMEM_DESC_BYTES: usize = 0x54;
/// `ctxDma` 4: the FBIF aperture `s_prepareHsFalconWithLoader` points at coherent system memory.
pub const BL_CTX_DMA: u32 = 4;

/// The bootloader's DMEM descriptor for `fw` with its code at `code_dma` and its data at `data_dma`
/// (`s_prepareHsFalconWithLoader`); reserved, signature, entry point, argc and argv are 0.
pub fn write_bl_dmem_desc(
    out: &mut [u8],
    code_dma: u64,
    data_dma: u64,
    fw: &FwsecV2,
) -> Result<()> {
    zero(span_mut(out, 0, BL_DMEM_DESC_BYTES)?);
    wr32(out, 0x20, BL_CTX_DMA)?;
    wr64(out, 0x24, code_dma)?;
    wr32(out, 0x2c, fw.imem_ns_pa)?;
    wr32(out, 0x30, fw.imem_ns_size)?;
    wr32(out, 0x34, fw.imem_sec_pa)?;
    wr32(out, 0x38, fw.imem_sec_size)?;
    wr64(out, 0x40, data_dma)?;
    wr32(out, 0x48, fw.dmem_size)
}

/// `sizeof(FALCON_APPLICATION_INTERFACE_HEADER_V1)` (`version`, `headerSize`, `entrySize`, `entryCount`).
/// 620.73.04 starts the entry walk here and ignores the declared `headerSize`.
const FALCON_APP_IFACE_HDR_BYTES: usize = 4;

/// Size of one `FALCON_APPLICATION_INTERFACE_ENTRY_V1` (`{ NvU32 id; NvU32 dmemOffset; }`).
const FALCON_APP_IFACE_ENTRY_BYTES: usize = 8;

/// `sizeof(FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3)` at its 620.73.04 layout.
const FALCON_DMEM_MAPPER_BYTES: usize = 64;

/// `NV_PGC6_AON_FRTS_INPUT_WPR_SIZE_SECURE_SCRATCH_GROUP_03_0_WPR_SIZE_1MB_IN_4K`: the FRTS region size
/// the closed driver always programs (`kvbiosPrepareFwsecCmd_TU102`), as a register default rather
/// than from the WPR layout.
const FWSEC_FRTS_REGION_SIZE_4K: u32 = 0x100;

/// Native command sizes, including the FRTS structure's alignment padding.
const FWSEC_FRTS_CMD_BYTES: usize = 48;
const FWSEC_READ_VBIOS_DESC_BYTES: usize = 24;
const FALCON_DMEM_INIT_CMD_OFFSET: usize = 44;

fn mapper(dmem: &[u8], interface: u32, unique: bool) -> Result<(usize, u32, usize)> {
    let ih = interface as usize;
    let count = usize::from(rd8(dmem, ih + 3)?);
    if count < 2 {
        return Err(Error::BadLayout); // "too few interface entries found for FWSEC cmd"
    }
    let mut app = ih + FALCON_APP_IFACE_HDR_BYTES;
    let mut map: Option<usize> = None;
    let mut last_dmem_offset = 0u32;
    for _ in 0..count {
        span(dmem, app, FALCON_APP_IFACE_ENTRY_BYTES)?;
        last_dmem_offset = rd32(dmem, app + 4)?;
        if rd32(dmem, app)? == 4 {
            // FALCON_APPLICATION_INTERFACE_ENTRY_ID_DMEMMAPPER
            let m = last_dmem_offset as usize;
            span(dmem, m, FALCON_DMEM_MAPPER_BYTES)?;
            if unique && map.is_some() {
                return Err(Error::BadLayout);
            }
            map = Some(m);
        }
        app += FALCON_APP_IFACE_ENTRY_BYTES;
    }
    let map = map.ok_or(Error::NotFound)?; // "failed to find required interface entry"

    Ok((map, last_dmem_offset, app))
}

// The generic reference patcher keeps last-match behavior. A prepared V3
// image must preserve its interface, mapper, arguments and signature together.
fn validate_v3_patches(dmem: &[u8], fw: &Fwsec, command: u32) -> Result<()> {
    let (map, _, table_end) = mapper(dmem, fw.interface, true)?;
    let start = fw.interface as usize;
    let args = if command == FWSEC_CMD_FRTS {
        FWSEC_FRTS_CMD_BYTES
    } else {
        FWSEC_READ_VBIOS_DESC_BYTES
    };
    let regions = [
        (start, table_end - start),
        (map, FALCON_DMEM_MAPPER_BYTES),
        (rd32(dmem, map + 8)? as usize, args),
        (fw.ucode.dmem_sign as usize, fw.ucode.sig_size as usize),
    ];
    for (i, &(base, size)) in regions.iter().enumerate() {
        span(dmem, base, size)?;
        for &(previous, length) in &regions[..i] {
            if base < previous + length && previous < base + size {
                return Err(Error::BadLayout);
            }
        }
    }
    Ok(())
}

/// Patches FWSEC's DMEM (a copy in the image buffer, `dmem` = its DMEM part) through the DMEM-mapper application
/// interface: the command to run and its arguments (FRTS: the FRTS region, 4 KiB units). Returns the command
/// buffer's DMEM offset.
///
/// Follows 620.73.04 `kvbiosPatchFwsecCmd_TU102` exactly, including the parts that differ from nouveau:
/// at least two interface entries are required, the first entry is read at a fixed `sizeof(header)` and
/// entries are walked at a fixed 8-byte stride (neither declared size is used), the mapper's signature is
/// not checked, and the
/// command block is bounded against the *last walked entry's* `dmemOffset + cmdBufferSize` rather than
/// against the command buffer's own offset. Only the final write is additionally kept inside `dmem`,
/// where the closed driver would memcpy blind.
pub fn patch_fwsec_dmem(dmem: &mut [u8], interface: u32, cmd: u32, frts_addr: u64) -> Result<u32> {
    // `sizeof(FWSECLIC_FRTS_CMD)` / `sizeof(FWSECLIC_READ_VBIOS_DESC)`: 44 usable bytes plus the four
    // bytes of tail padding the 8-byte-aligned `NvU64` member adds; the closed driver copies the whole
    // struct, and bounds the command against that size.
    let args = if cmd == FWSEC_CMD_FRTS {
        FWSEC_FRTS_CMD_BYTES
    } else {
        FWSEC_READ_VBIOS_DESC_BYTES
    };

    let (map, last_dmem_offset, _) = mapper(dmem, interface, false)?;
    let c = rd32(dmem, map + 8)? as usize; // cmd_in_buffer_offset
    wr32(dmem, map + FALCON_DMEM_INIT_CMD_OFFSET, cmd)?;
    if c >= dmem.len() {
        return Err(Error::Truncated);
    }
    // The closed driver's bound (a quirk: it adds to the entry's dmemOffset, not to `c`).
    let quirk_end = last_dmem_offset
        .checked_add(args as u32)
        .ok_or(Error::Truncated)? as usize;
    if quirk_end > dmem.len() {
        return Err(Error::Truncated);
    }
    span(dmem, c, args)?; // the write itself must also stay inside dmem

    // FWSECLIC_READ_VBIOS_DESC: version 1, size 24, gfwImageOffset 0, gfwImageSize 0, flags 2
    wr32(dmem, c, 1)?;
    wr32(dmem, c + 4, FWSEC_READ_VBIOS_DESC_BYTES as u32)?;
    wr64(dmem, c + 8, 0)?;
    wr32(dmem, c + 16, 0)?;
    wr32(dmem, c + 20, 2)?;
    if cmd == FWSEC_CMD_FRTS {
        // FWSECLIC_FRTS_REGION_DESC: version 1, size 20, offset >> 12, size (1 MiB in 4K), media FB (2)
        wr32(dmem, c + 24, 1)?;
        wr32(dmem, c + 28, 20)?;
        wr32(dmem, c + 32, (frts_addr >> 12) as u32)?;
        wr32(dmem, c + 36, FWSEC_FRTS_REGION_SIZE_4K)?;
        wr32(dmem, c + 40, 2)?;
    }
    Ok(c as u32)
}
