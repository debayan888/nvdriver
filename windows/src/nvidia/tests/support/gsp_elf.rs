// SPDX-License-Identifier: MIT
// Copyright (c) 2026 QuixiAI / Eric Hartford
// Synthetic ELF fixture adapted from nvdriver's gsp_transport test builder.
// No vendor firmware bytes are present.
pub fn build(image: &[u8], signature: &[u8], version: &[u8], signature_name: &str) -> Vec<u8> {
    let mut strings = vec![0];
    let names = [".fwimage", ".fwversion", signature_name, ".shstrtab"];
    let mut offsets = Vec::new();
    for name in names {
        offsets.push(strings.len() as u32);
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
    }
    let sections = [image, version, signature, &strings];
    let mut elf = vec![0_u8; 64];
    elf[..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1, 1]);
    let mut extents = Vec::new();
    for section in sections {
        extents.push((elf.len() as u64, section.len() as u64));
        elf.extend_from_slice(section);
    }
    let table = elf.len() as u64;
    elf[40..48].copy_from_slice(&table.to_le_bytes());
    elf[58..60].copy_from_slice(&64_u16.to_le_bytes());
    elf[60..62].copy_from_slice(&5_u16.to_le_bytes());
    elf[62..64].copy_from_slice(&4_u16.to_le_bytes());
    elf.extend_from_slice(&[0; 64]);
    for i in 0..4 {
        let mut header = [0; 64];
        header[..4].copy_from_slice(&offsets[i].to_le_bytes());
        header[4..8].copy_from_slice(&(if i == 3 { 3_u32 } else { 1 }).to_le_bytes());
        header[24..32].copy_from_slice(&extents[i].0.to_le_bytes());
        header[32..40].copy_from_slice(&extents[i].1.to_le_bytes());
        elf.extend_from_slice(&header);
    }
    elf
}
