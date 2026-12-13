//! Synthetic firmware records only. These tests neither contain proprietary
//! firmware nor execute a GPU. Layout evidence: analysis/fwsec-port.md.
use nv_win_core::gpu::fwsec::{
    find_fwsec, find_fwsec_for_arch, parse_fwsec, parse_fwsec_v2, patch_fwsec_dmem,
    write_bl_dmem_desc, FwsecCommand, FwsecV3Plan, HsUcode, VbiosFwsec, BL_DMEM_DESC_BYTES,
    FWSEC_CMD_FRTS, FWSEC_CMD_SB,
};
use nv_win_core::gpu::ga10x_gsp::LayoutError;

fn w16(b: &mut [u8], offset: usize, value: u16) {
    b[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn w32(b: &mut [u8], offset: usize, value: u32) {
    b[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn r32(b: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(b[offset..offset + 4].try_into().unwrap())
}

fn rom() -> Vec<u8> {
    let mut b = vec![0u8; 0x2000];
    w16(&mut b, 0, 0xaa55);
    w16(&mut b, 0x18, 0x40);
    w16(&mut b, 0x50, 0x10); // PCI image: 8 KiB, final image.
    b[0x55] = 0x80;
    b[0x200..0x205].copy_from_slice(&[0xff, 0xb8, b'B', b'I', b'T']);
    b[0x209..0x20b].copy_from_slice(&[6, 1]);
    b[0x20c..0x20e].copy_from_slice(&[b'p', 2]);
    w16(&mut b, 0x20e, 4);
    w16(&mut b, 0x210, 0x280);
    w32(&mut b, 0x280, 0x300);
    b[0x301..0x305].copy_from_slice(&[4, 6, 1, 0x85]);
    w32(&mut b, 0x306, 0x400);
    w32(&mut b, 0x400, ((44 + 3 * 384) << 16) | (3 << 8) | 1);
    w32(&mut b, 0x404, 0x500); // StoredSize
    w32(&mut b, 0x408, 0x200); // signature destination within DMEM
    w32(&mut b, 0x40c, 0x20); // interface within DMEM
    w32(&mut b, 0x414, 0x100); // IMEMLoadSize
    w32(&mut b, 0x420, 0x400); // DMEMLoadSize
    w16(&mut b, 0x424, 0x400); // GSP engine
    b[0x426] = 9;
    b[0x427] = 3;
    w16(&mut b, 0x428, 7);
    b
}

fn dmem() -> Vec<u8> {
    let mut b = vec![0xa5; 0x800];
    // Deliberately unusual declared header/entry strides. NVIDIA walks fixed
    // four/eight-byte records and does not validate the mapper signature.
    b[0x100..0x104].copy_from_slice(&[1, 8, 16, 2]);
    w32(&mut b, 0x104, 4);
    w32(&mut b, 0x108, 0x200);
    w32(&mut b, 0x10c, 0x99);
    w32(&mut b, 0x110, 0x300);
    w32(&mut b, 0x208, 0x700);
    w32(&mut b, 0x20c, 48);
    b
}

fn executable_fixture() -> Vec<u8> {
    let mut b = rom();
    for index in 0..3 {
        b[0x42c + index * 384..0x42c + (index + 1) * 384].fill(0x60 + index as u8);
    }
    let image = 0x8ac;
    b[image..image + 0x100].fill(0x37);
    let d = image + 0x100;
    b[d + 0x20..d + 0x24].copy_from_slice(&[1, 4, 8, 2]);
    w32(&mut b, d + 0x24, 4);
    w32(&mut b, d + 0x28, 0x80);
    w32(&mut b, d + 0x2c, 0x99);
    w32(&mut b, d + 0x30, 0x180);
    w32(&mut b, d + 0x88, 0x100);
    w32(&mut b, d + 0x8c, 48);
    b
}

#[test]
fn complete_v3_preparation_selects_signed_bytes_and_builds_frts() {
    let b = executable_fixture();
    let plan = FwsecV3Plan::from_vbios(
        &b,
        3,
        FwsecCommand::Frts {
            framebuffer_offset: 0x5_ffe0_0000,
        },
    )
    .unwrap();
    assert_eq!(plan.required_image_bytes(), 0x500);
    let mut output = vec![0xa5; 0x510];
    let ready = plan.write_image(&mut output).unwrap();
    assert_eq!(ready.used_bytes, 0x500);
    assert_eq!(ready.signature_index, 2);
    assert_eq!(ready.command_offset, 0x100);
    assert!(output[..0x100].iter().all(|v| *v == 0x37));
    assert_eq!(r32(&output, 0x100 + 0x80 + 44), FWSEC_CMD_FRTS);
    assert_eq!(r32(&output, 0x200 + 32), 0x5ffe00);
    assert!(output[0x300..0x480].iter().all(|v| *v == 0x62));
    assert!(output[0x500..].iter().all(|v| *v == 0xa5));
    let mut short = vec![0xa5; 0x4ff];
    assert!(plan.write_image(&mut short).is_err());
    assert!(short.iter().all(|v| *v == 0xa5));
}

#[test]
fn preparation_rejects_missing_signature_and_zero_frts_offset() {
    let mut b = executable_fixture();
    assert!(FwsecV3Plan::from_vbios(
        &b,
        3,
        FwsecCommand::Frts {
            framebuffer_offset: 0
        }
    )
    .is_err());
    assert!(FwsecV3Plan::from_vbios(&b, u32::MAX, FwsecCommand::RestoreBootState).is_err());
    // The ROM contains sufficient bytes, but the descriptor declares only one
    // signature. Selecting its third signature must not read into firmware code.
    w32(&mut b, 0x400, ((44 + 384) << 16) | (3 << 8) | 1);
    assert!(FwsecV3Plan::from_vbios(&b, 3, FwsecCommand::RestoreBootState).is_err());
}

#[test]
fn command_bounds_use_raw_dmem_size_before_alignment_padding() {
    let mut b = executable_fixture();
    w32(&mut b, 0x420, 0x381); // padded to 0x400 in the prepared image
    w32(&mut b, 0x8ac + 0x100 + 0x88, 0x368);
    let plan = FwsecV3Plan::from_vbios(
        &b,
        3,
        FwsecCommand::Frts {
            framebuffer_offset: 0x100000,
        },
    )
    .unwrap();
    assert_eq!(plan.required_image_bytes(), 0x500);
    // The command would fit in padded DMEM but exceeds the stored DMEM image.
    assert!(plan.write_image(&mut vec![0; 0x500]).is_err());
}

#[test]
fn ada_v3_discovery_and_signature_layout() {
    let b = rom();
    let vb = find_fwsec_for_arch(&b, false).unwrap();
    assert_eq!(vb.desc, 0x400);
    assert_eq!(vb.image0_size, 0x2000);
    let f = parse_fwsec(&b, &vb).unwrap();
    assert_eq!(f.rom_sigs, 0x42c);
    assert_eq!(f.rom_image, 0x8ac);
    assert_eq!(f.rom_image_len, 0x500);
    assert_eq!(f.interface, 0x20);
    assert_eq!(f.ucode.image_len, 0x500);
    assert_eq!(f.ucode.sig_base_img, 0x300);
    assert_eq!(f.ucode.fuse_register(), Ok(0x8241e0));
    assert_eq!(f.ucode.signature_index(0), Ok(0));
    assert_eq!(f.ucode.signature_index(1), Ok(1));
    assert_eq!(f.ucode.signature_index(3), Ok(2));
    assert!(f.ucode.signature_index(0xff).is_err());
}

#[test]
fn architecture_filter_skips_a_turing_descriptor_on_ada() {
    let mut b = rom();
    b[0x303] = 2;
    b[0x304] = 0x05;
    w32(&mut b, 0x306, 0x600);
    w32(&mut b, 0x600, (60 << 16) | (2 << 8) | 1);
    b[0x30a] = 0x85;
    w32(&mut b, 0x30c, 0x400);
    assert_eq!(find_fwsec(&b).unwrap().desc, 0x600);
    assert_eq!(find_fwsec_for_arch(&b, true).unwrap().desc, 0x600);
    assert_eq!(find_fwsec_for_arch(&b, false).unwrap().desc, 0x400);
    w32(&mut b, 0x400, (44 << 16) | (3 << 8)); // no versioned flag
    assert_eq!(find_fwsec_for_arch(&b, false), Err(LayoutError::NotFound));
}

#[test]
fn malformed_v3_records_and_missing_ranges_are_refused() {
    let b = rom();
    let vb = find_fwsec(&b).unwrap();
    for (offset, value) in [
        (0x400, 0),
        (0x400, (40 << 16) | (3 << 8) | 1),
        (0x408, u32::MAX),
        (0x40c, 0x400),
        (0x414, 0x101),
        (0x420, u32::MAX),
        (0x424, 0x0009_0400), // zero signature count
    ] {
        let mut bad = b.clone();
        w32(&mut bad, offset, value);
        assert!(parse_fwsec(&bad, &vb).is_err(), "field {offset:#x}");
    }
    for len in [0, 1, 0x200, 0x20f, 0x281, 0x307, 0x403, 0x42b] {
        assert!(find_fwsec(&b[..len]).is_err(), "length {len:#x}");
    }
    for len in [0x42c, 0x8ab, 0xdab] {
        assert!(parse_fwsec(&b[..len], &vb).is_err(), "length {len:#x}");
    }
    for pointer in [u32::MAX, u32::MAX - 1, u32::MAX - 2] {
        let mut bad = b.clone();
        w32(&mut bad, 0x280, pointer);
        assert_eq!(find_fwsec(&bad), Err(LayoutError::Truncated));
    }
}

#[test]
fn public_ucode_inputs_cannot_underflow_signature_selection() {
    let invalid = HsUcode::default();
    assert_eq!(invalid.signature_index(0), Err(LayoutError::NotFound));
    assert_eq!(invalid.fuse_register(), Err(LayoutError::BadLayout));
    let unsupported_engine = HsUcode {
        sig_count: 1,
        ucode_id: 17,
        ..HsUcode::default()
    };
    assert!(unsupported_engine.fuse_register().is_err());
}

#[test]
fn frts_command_matches_the_published_native_layout() {
    let mut b = dmem();
    assert_eq!(
        patch_fwsec_dmem(&mut b, 0x100, FWSEC_CMD_FRTS, 0x5_ffe0_0000),
        Ok(0x700)
    );
    let expected = [1, 24, 0, 0, 0, 2, 1, 20, 0x5ffe00, 0x100, 2];
    for (i, word) in expected.into_iter().enumerate() {
        assert_eq!(r32(&b, 0x700 + 4 * i), word, "word {i}");
    }
    assert_eq!(r32(&b, 0x22c), FWSEC_CMD_FRTS);
    // Native structure has four bytes of trailing padding; preserve existing
    // bytes there rather than treating them as protocol fields.
    assert_eq!(r32(&b, 0x72c), 0xa5a5_a5a5);
    assert_eq!(b[0x730], 0xa5);
}

#[test]
fn secure_boot_command_changes_only_its_24_byte_payload() {
    let mut b = dmem();
    assert_eq!(patch_fwsec_dmem(&mut b, 0x100, FWSEC_CMD_SB, 0), Ok(0x700));
    assert_eq!(r32(&b, 0x22c), FWSEC_CMD_SB);
    assert_eq!(r32(&b, 0x714), 2);
    assert!(b[0x718..0x730].iter().all(|byte| *byte == 0xa5));
}

#[test]
fn truncated_interfaces_and_native_command_extent_are_refused() {
    let b = dmem();
    for interface in [u32::MAX, u32::MAX - 2, 0x7fe, 0x800] {
        assert!(patch_fwsec_dmem(&mut b.clone(), interface, FWSEC_CMD_SB, 0).is_err());
    }
    for count in [0, 1, 255] {
        let mut bad = b.clone();
        bad[0x103] = count;
        assert!(patch_fwsec_dmem(&mut bad, 0x100, FWSEC_CMD_SB, 0).is_err());
    }
    let mut bad = b.clone();
    w32(&mut bad, 0x208, 0x7d4); // 44 bytes fit, native 48 do not.
    assert!(patch_fwsec_dmem(&mut bad, 0x100, FWSEC_CMD_FRTS, 0).is_err());
    assert!(patch_fwsec_dmem(&mut bad, 0x100, FWSEC_CMD_SB, 0).is_ok());
    w32(&mut bad, 0x208, 0x700);
    w32(&mut bad, 0x110, 0x7e0); // NVIDIA's last-entry-offset bound
    assert!(patch_fwsec_dmem(&mut bad, 0x100, FWSEC_CMD_FRTS, 0).is_err());
}

#[test]
fn turing_v2_and_loader_descriptor_keep_their_own_layout() {
    let fields = [
        (60 << 16) | (2 << 8) | 1,
        0,
        0,
        0,
        0x40,
        0,
        0x300,
        0,
        0x100,
        0x180,
        0x300,
        0,
        0x120,
        0,
        0,
    ];
    let mut b = vec![0u8; 0x1000];
    for (i, value) in fields.into_iter().enumerate() {
        w32(&mut b, 0x400 + i * 4, value);
    }
    let vb = VbiosFwsec {
        desc: 0x400,
        ..VbiosFwsec::default()
    };
    let f = parse_fwsec_v2(&b, &vb).unwrap();
    assert_eq!((f.rom_code, f.rom_data), (0x43c, 0x73c));
    assert_eq!((f.imem_sec_pa, f.imem_sec_size), (0x100, 0x200));
    assert_eq!((f.code_bytes(), f.data_bytes()), (0x300, 0x200));
    let mut out = [0xa5; BL_DMEM_DESC_BYTES];
    write_bl_dmem_desc(&mut out, 0x1_2345_6700, 0x8900, &f).unwrap();
    assert_eq!(r32(&out, 0x20), 4);
    assert_eq!(r32(&out, 0x24), 0x2345_6700);
    assert_eq!(r32(&out, 0x28), 1);
    assert_eq!(r32(&out, 0x40), 0x8900);
    assert_eq!(r32(&out, 0x48), 0x120);
    assert!(out[..0x20].iter().all(|byte| *byte == 0));
    assert!(write_bl_dmem_desc(&mut out[..BL_DMEM_DESC_BYTES - 1], 0, 0, &f).is_err());
    assert!(parse_fwsec(&b, &vb).is_err());
}

#[test]
fn deterministic_malformed_input_sweep_never_panics() {
    let base = rom();
    let offsets = [
        0x18, 0x209, 0x20c, 0x280, 0x301, 0x304, 0x306, 0x400, 0x408, 0x40c, 0x414, 0x420, 0x424,
        0x428,
    ];
    let mut seed = 0x4050_1234u32;
    for i in 0..2048 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let mut b = base.clone();
        w32(&mut b, offsets[i % offsets.len()], seed);
        let len = if i % 3 == 0 {
            (seed as usize) % b.len()
        } else {
            b.len()
        };
        if let Ok(vb) = find_fwsec(&b[..len]) {
            let _ = parse_fwsec(&b[..len], &vb);
            let _ = parse_fwsec_v2(&b[..len], &vb);
        }
        let mut data = dmem();
        w32(&mut data, [0x104, 0x108, 0x110, 0x208][i % 4], seed);
        let _ = patch_fwsec_dmem(&mut data, 0x100, FWSEC_CMD_FRTS, 0x1234_5000);
    }
}

#[test]
fn v3_retains_virtual_instruction_address_distinct_from_physical_placement() {
    let mut b = executable_fixture();
    w32(&mut b, 0x410, 0x300); // IMEMPhysBase
    w32(&mut b, 0x418, 0x1200); // IMEMVirtBase at public V3 offset 24
    let vb = find_fwsec(&b).unwrap();
    let f = parse_fwsec(&b, &vb).unwrap();
    assert_eq!((f.ucode.imem_base, f.ucode.boot_addr), (0x300, 0x1200));
    let plan = FwsecV3Plan::from_vbios(&b, 0, FwsecCommand::RestoreBootState).unwrap();
    let mut output = vec![0; plan.required_image_bytes()];
    assert_eq!(
        plan.write_image(&mut output).unwrap().ucode.boot_addr,
        0x1200
    );
}

#[test]
fn v3_rejects_aliases_and_duplicate_mappers_before_copy() {
    let dmem = 0x8ac + 0x100;
    for (field, value) in [
        (dmem + 0x88, 0x20),  // interface
        (dmem + 0x88, 0xbf),  // mapper's last byte
        (dmem + 0x88, 0x1d1), // command tail overlaps signature by one byte
        (0x408, 0x80),        // signature covers mapper
        (0x408, 0x20),        // signature covers interface
        (dmem + 0x2c, 4),     // duplicate mapper
    ] {
        let mut rom = executable_fixture();
        w32(&mut rom, field, value);
        let plan = FwsecV3Plan::from_vbios(
            &rom,
            3,
            FwsecCommand::Frts {
                framebuffer_offset: 1 << 20,
            },
        )
        .unwrap();
        let mut output = [0xa5; 0x500];
        assert_eq!(
            plan.write_image(&mut output).unwrap_err(),
            LayoutError::BadLayout
        );
        assert_eq!(output, [0xa5; 0x500]);
    }
    for offset in [0xc0, 0x1d0, 0x380] {
        let mut rom = executable_fixture();
        w32(&mut rom, dmem + 0x88, offset);
        let plan = FwsecV3Plan::from_vbios(
            &rom,
            3,
            FwsecCommand::Frts {
                framebuffer_offset: 1 << 20,
            },
        )
        .unwrap();
        assert_eq!(
            plan.write_image(&mut [0; 0x500]).unwrap().command_offset,
            offset
        );
    }
}
