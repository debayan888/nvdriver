//! Offline differential corpus; compiled only by check_fwsec_linux_parity.py.
use linux_ref::gpu::ga10x_gsp as reference;
use windows_port::gpu::fwsec as port;

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn same(a: impl core::fmt::Debug, b: impl core::fmt::Debug, label: &str, checks: &mut usize) {
    assert_eq!(format!("{a:?}"), format!("{b:?}"), "{label}");
    *checks += 1;
}
fn rom() -> Vec<u8> {
    let mut b = vec![0; 0x2000];
    put16(&mut b, 0, 0xaa55);
    put16(&mut b, 0x18, 0x40);
    put16(&mut b, 0x50, 0x10);
    b[0x55] = 0x80;
    b[0x200..0x205].copy_from_slice(&[0xff, 0xb8, b'B', b'I', b'T']);
    b[0x209] = 6;
    b[0x20a] = 1;
    b[0x20c] = b'p';
    b[0x20d] = 2;
    put16(&mut b, 0x20e, 4);
    put16(&mut b, 0x210, 0x280);
    put32(&mut b, 0x280, 0x300);
    b[0x301..0x305].copy_from_slice(&[4, 6, 1, 0x85]);
    put32(&mut b, 0x306, 0x400);
    put32(&mut b, 0x400, ((44 + 3 * 384) << 16) | (3 << 8) | 1);
    put32(&mut b, 0x404, 0x500);
    put32(&mut b, 0x408, 0x200);
    put32(&mut b, 0x40c, 0x20);
    put32(&mut b, 0x414, 0x100);
    put32(&mut b, 0x420, 0x400);
    put16(&mut b, 0x424, 0x400);
    b[0x426] = 9;
    b[0x427] = 3;
    put16(&mut b, 0x428, 7);
    b
}

fn compare_rom(b: &[u8], checks: &mut usize) {
    same(
        port::find_fwsec(b),
        reference::find_fwsec(b),
        "find",
        checks,
    );
    for v2 in [false, true] {
        same(
            port::find_fwsec_for_arch(b, v2),
            reference::find_fwsec_for_arch(b, v2),
            "filtered find",
            checks,
        );
    }
    let w = port::VbiosFwsec {
        desc: 0x400,
        ..Default::default()
    };
    let l = reference::VbiosFwsec {
        desc: 0x400,
        ..Default::default()
    };
    let mut projection = port::parse_fwsec(b, &w);
    if let Ok(firmware) = &mut projection {
        // Intentional correction: public V3 IMEMVirtBase is retained; Linux
        // hardcodes zero. Check that field separately, then compare the rest.
        assert_eq!(
            firmware.ucode.boot_addr,
            u32::from_le_bytes(b[0x418..0x41c].try_into().unwrap())
        );
        firmware.ucode.boot_addr = 0;
    }
    same(
        projection,
        reference::parse_fwsec(b, &l),
        "V3 parse (explicit Linux projection)",
        checks,
    );
    same(
        port::parse_fwsec_v2(b, &w),
        reference::parse_fwsec_v2(b, &l),
        "V2 parse",
        checks,
    );
}

fn main() {
    let mut checks = 0;
    let base = rom();
    for len in 0..=base.len() {
        compare_rom(&base[..len], &mut checks);
    }
    let mut v2 = base.clone();
    for (i, v) in [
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
    ]
    .into_iter()
    .enumerate()
    {
        put32(&mut v2, 0x400 + i * 4, v);
    }
    compare_rom(&v2, &mut checks);
    let wf = port::parse_fwsec_v2(
        &v2,
        &port::VbiosFwsec {
            desc: 0x400,
            ..Default::default()
        },
    )
    .unwrap();
    let lf = reference::parse_fwsec_v2(
        &v2,
        &reference::VbiosFwsec {
            desc: 0x400,
            ..Default::default()
        },
    )
    .unwrap();
    for len in 0..100 {
        let mut w = vec![0xa5; len];
        let mut l = w.clone();
        same(
            port::write_bl_dmem_desc(&mut w, 0x1234567800, 0x9876543200, &wf),
            reference::write_bl_dmem_desc(&mut l, 0x1234567800, 0x9876543200, &lf),
            "V2 loader",
            &mut checks,
        );
        same(w, l, "V2 loader bytes", &mut checks);
    }
    let mut seed = 0x4050abcd_u32;
    let fields = [
        0x18, 0x209, 0x20c, 0x280, 0x301, 0x304, 0x306, 0x400, 0x408, 0x40c, 0x414, 0x420, 0x424,
        0x428, 0x418,
    ];
    for i in 0..4096 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let mut b = if i % 2 == 0 { base.clone() } else { v2.clone() };
        put32(&mut b, fields[i % fields.len()], seed);
        compare_rom(&b, &mut checks);
        let mut w = vec![0xa5; 0x800];
        w[0x100..0x104].copy_from_slice(&[1, 8, 16, 2]);
        put32(&mut w, 0x104, 4);
        put32(&mut w, 0x108, 0x200);
        put32(&mut w, 0x10c, 0x99);
        put32(&mut w, 0x110, 0x300);
        put32(&mut w, 0x208, 0x700);
        if i % 7 != 0 {
            put32(&mut w, [0x104, 0x108, 0x110, 0x208, 0x20c][i % 5], seed);
        }
        let mut l = w.clone();
        let cmd = if i % 2 == 0 {
            port::FWSEC_CMD_FRTS
        } else {
            port::FWSEC_CMD_SB
        };
        same(
            port::patch_fwsec_dmem(&mut w, 0x100, cmd, 0x5ffe00000),
            reference::patch_fwsec_dmem(&mut l, 0x100, cmd, 0x5ffe00000),
            "DMEM status",
            &mut checks,
        );
        same(w, l, "DMEM bytes", &mut checks);
    }
    for engine in [0x400, 1, 4, 0] {
        for count in 1..=4 {
            for version in 0..=15 {
                let w = port::HsUcode {
                    engine_id: engine,
                    sig_count: count,
                    fuse_ver: version,
                    ucode_id: 9,
                    ..Default::default()
                };
                let l = reference::HsUcode {
                    engine_id: engine,
                    sig_count: count,
                    fuse_ver: version,
                    ucode_id: 9,
                    ..Default::default()
                };
                same(
                    w.fuse_register(),
                    l.fuse_register(),
                    "fuse address",
                    &mut checks,
                );
                for fuse in [0, 1, 3, 7, 15, u32::MAX] {
                    same(
                        w.signature_index(fuse),
                        l.signature_index(fuse),
                        "signature index",
                        &mut checks,
                    );
                }
            }
        }
    }
    println!("{{\"passed\":true,\"comparisons\":{checks},\"scope\":\"synthetic Linux/Windows preparation; V3 boot_addr intentionally retained from IMEMVirtBase and projected to Linux zero for other-field comparison\"}}");
}
