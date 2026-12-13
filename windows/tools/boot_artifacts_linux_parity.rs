//! Host-only comparison. Vendor files, when supplied, stay outside the checkout.
mod fixture;
use linux_ref::gpu::ga10x_gsp as reference;
use windows_port::gpu::boot_artifacts as port;

fn compare(blob: &[u8]) {
    assert_eq!(
        format!("{:?}", port::parse_booter(blob)),
        format!("{:?}", reference::parse_booter(blob))
    );
}

fn prepared(blob: &[u8], fuse: u32) -> bool {
    let reference = reference::parse_booter(blob).unwrap();
    let selected = reference.ucode.signature_index(fuse);
    let actual = port::BooterPlan::from_blob(blob, fuse);
    match selected {
        Err(error) => {
            assert_eq!(format!("{:?}", actual.unwrap_err()), format!("{error:?}"));
            false
        }
        Ok(index) => {
            let plan = actual.unwrap();
            assert_eq!(plan.signature_index(), index);
            let u = reference.ucode;
            let start = reference.data_off as usize;
            let mut expected = blob[start..start + u.image_len as usize].to_vec();
            let offset = reference.sigs_off as usize + index as usize * u.sig_size as usize;
            expected[u.sig_base_img as usize..(u.sig_base_img + u.sig_size) as usize]
                .copy_from_slice(&blob[offset..offset + u.sig_size as usize]);
            let mut actual = vec![0xa5; expected.len() + 16];
            assert_eq!(plan.write_image(&mut actual), Ok(expected.len()));
            assert_eq!(&actual[..expected.len()], expected);
            assert_eq!(&actual[expected.len()..], &[0xa5; 16]);
            true
        }
    }
}

fn hs_geometry(blob: &[u8], id: u32, register: u32) {
    let layout = port::parse_booter(blob).unwrap();
    assert_eq!(layout.ucode.ucode_id, id);
    assert_eq!(layout.ucode.fuse_register().unwrap(), register);
    assert_eq!(
        layout.ucode.engine_id, 1,
        "current public Booter/scrubber SEC2 profile"
    );
    assert!(windows_port::gpu::falcon_hs::HsLaunchPlan::new(
        windows_port::gpu::falcon_reset::AdaFalcon::Sec2,
        &layout.ucode,
        0x12_3400_0000,
        layout.ucode.image_len as usize
    )
    .is_ok());
}

fn riscv(blob: &[u8]) {
    let (expected, code, data, manifest) = reference::parse_riscv_bootloader(blob).unwrap();
    let plan = port::RiscvBootImage::from_wrapper(blob).unwrap();
    assert_eq!(plan.image(), expected);
    let desc = plan.descriptor();
    assert_eq!(
        (desc.code_offset, desc.data_offset, desc.manifest_offset),
        (code, data, manifest)
    );
    let mut output = vec![0xa5; plan.allocation_bytes() + 16];
    let length = plan.write_image(&mut output).unwrap();
    assert_eq!(&output[..expected.len()], expected);
    assert!(output[expected.len()..length].iter().all(|v| *v == 0));
    assert_eq!(&output[length..], &[0xa5; 16]);
}

fn main() {
    let (mut parses, mut selections, mut copies, mut riscv_cases) = (0, 0, 0, 0);
    for count in 1..=16 {
        for size in [128, 256, 384] {
            for seed in [0, 0x5a, 0xff] {
                let blob = fixture::booter(count, size, seed);
                compare(&blob);
                parses += 1;
                for fuse in [0, 1, 2, 3, 4, 7, 0xff, 0x8000_0000, u32::MAX] {
                    copies += usize::from(prepared(&blob, fuse));
                    selections += 1;
                }
                // Corrupt every structural word, including indirect pointers,
                // signature lengths and app extents. Compare result/error order.
                let data = u32::from_le_bytes(blob[16..20].try_into().unwrap()) as usize;
                for offset in (0..60)
                    .step_by(4)
                    .chain((60 + count as usize * size as usize..data).step_by(4))
                {
                    for value in [0, 1, 255, 256, 4096, u32::MAX] {
                        let mut mutated = blob.clone();
                        fixture::put(&mut mutated, offset, value);
                        compare(&mutated);
                        parses += 1;
                    }
                }
            }
        }
    }
    let blob = fixture::booter(2, 384, 0x42);
    for length in 0..blob.len() {
        compare(&blob[..length]);
        parses += 1;
    }
    for version in [5, 6, 7] {
        for debug_count in [0, 1, 5] {
            for length in [1024, 4095, 4096, 4097] {
                let image = (0..length)
                    .map(|n| (n as u8).wrapping_mul(29))
                    .collect::<Vec<_>>();
                let blob = fixture::wrapper(&fixture::descriptor(version, debug_count), &image);
                riscv(&blob);
                riscv_cases += 1;
            }
        }
    }
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    assert!(arguments.is_empty() || arguments.len() == 4 || arguments.len() == 5);
    let mut external = 0;
    let mut hs_plans = 0;
    if arguments.len() >= 4 {
        for path in &arguments[..2] {
            let blob = std::fs::read(path).unwrap();
            compare(&blob);
            hs_geometry(&blob, 3, 0x824148);
            hs_plans += 1;
            for fuse in [0, 1] {
                assert!(prepared(&blob, fuse));
            }
            assert!(!prepared(&blob, 2));
            external += 1;
        }
        let image = std::fs::read(&arguments[2]).unwrap();
        let desc = std::fs::read(&arguments[3]).unwrap();
        let blob = fixture::wrapper(&desc, &image);
        riscv(&blob);
        assert_eq!(
            port::RiscvBootImage::from_parts(&image, &desc)
                .unwrap()
                .image(),
            image
        );
        external += 1;
        if arguments.len() == 5 {
            let scrubber = std::fs::read(&arguments[4]).unwrap();
            compare(&scrubber);
            hs_geometry(&scrubber, 13, 0x824170);
            hs_plans += 1;
            assert!(prepared(&scrubber, 0));
            for fuse in [1, 2, u32::MAX] {
                prepared(&scrubber, fuse);
            }
            external += 1;
        }
    }
    println!("{{\"passed\":true,\"synthetic_booter_parse_comparisons\":{parses},\"synthetic_signature_selections\":{selections},\"synthetic_prepared_image_comparisons\":{copies},\"synthetic_riscv_image_comparisons\":{riscv_cases},\"external_production_artifacts\":{external},\"external_hs_geometry_profiles\":{hs_plans}}}");
}
