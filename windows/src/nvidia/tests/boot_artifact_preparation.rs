//! Structural preparation only. No firmware execution, authentication or hardware.
#[path = "support/boot_artifacts.rs"]
mod fixture;
use fixture::{booter, descriptor, put, wrapper};
use nv_win_core::gpu::boot_artifacts::{parse_booter, BooterPlan, RiscvBootImage};
use nv_win_core::gpu::ga10x_gsp::LayoutError;

#[test]
fn booter_signature_selection_preserves_source_and_destination_tail() {
    let source = booter(3, 384, 0x61);
    let original = source.clone();
    for (fuse, index) in [(0, 2), (1, 1), (2, 0), (3, 0)] {
        let plan = BooterPlan::from_blob(&source, fuse).unwrap();
        assert_eq!(plan.signature_index(), index);
        let layout = plan.layout();
        let mut output = vec![0xa5; 4112];
        assert_eq!(plan.write_image(&mut output), Ok(4096));
        let mut expected = source[layout.data_off as usize..].to_vec();
        expected[896..1280].fill(0x61 + index as u8);
        assert_eq!(&output[..4096], expected);
        assert_eq!(&output[4096..], &[0xa5; 16]);
        assert_eq!(source, original);
        let mut short = vec![0xa5; 4095];
        assert_eq!(plan.write_image(&mut short), Err(LayoutError::Truncated));
        assert!(short.iter().all(|b| *b == 0xa5));
    }
    assert!(BooterPlan::from_blob(&source, 4).is_err());
}

#[test]
fn booter_rejects_truncation_bad_extents_and_unknown_wrapper() {
    let source = booter(2, 384, 0x42);
    for n in 0..source.len() {
        assert!(
            BooterPlan::from_blob(&source[..n], 0).is_err(),
            "length {n}"
        );
    }
    let mut invalid = source.clone();
    put(&mut invalid, 4, 2);
    assert!(parse_booter(&invalid).is_ok()); // Low-level Linux-compatible parser.
    assert!(matches!(
        BooterPlan::from_blob(&invalid, 0),
        Err(LayoutError::Unsupported)
    ));
    let patch = 60 + 768;
    let load = patch + 24;
    for (offset, value) in [
        (0, 0),
        (12, u32::MAX),
        (16, u32::MAX),
        (28, 767),
        (patch, 767),
        (patch, 4096),
        (patch + 20, 0),
        (patch + 20, 17),
        (load + 4, 4097),
        (load + 12, 3327),
        (load + 24, 0),
    ] {
        let mut invalid = source.clone();
        put(&mut invalid, offset, value);
        assert!(
            BooterPlan::from_blob(&invalid, 0).is_err(),
            "offset {offset}, value {value}"
        );
    }
}

#[test]
fn riscv_versions_and_flexible_debug_descriptors_prepare_without_rewriting() {
    let image = (0..1103).map(|n| n as u8).collect::<Vec<_>>();
    for version in [5, 6, 7] {
        let desc = descriptor(version, 2);
        let source = wrapper(&desc, &image);
        let plan = RiscvBootImage::from_wrapper(&source).unwrap();
        assert_eq!(plan.image(), image);
        assert_eq!(plan.descriptor().version, version);
        assert_eq!(plan.descriptor().app_version, 1234);
        assert_eq!(plan.descriptor().code_offset, 512);
        assert_eq!(plan.allocation_bytes(), 4096);
        let mut output = vec![0xa5; 4112];
        assert_eq!(plan.write_image(&mut output), Ok(4096));
        assert_eq!(&output[..1103], image);
        assert!(output[1103..4096].iter().all(|b| *b == 0));
        assert_eq!(&output[4096..], &[0xa5; 16]);
        let mut short = vec![0xa5; 4095];
        assert!(plan.write_image(&mut short).is_err());
        assert!(short.iter().all(|b| *b == 0xa5));
    }
}

#[test]
fn riscv_requires_complete_known_descriptors_and_bounds_full_regions() {
    let image = vec![0xa5; 1024];
    for version in [5, 6, 7] {
        let desc = descriptor(version, 2);
        for n in 0..desc.len() {
            assert!(RiscvBootImage::from_parts(&image, &desc[..n]).is_err());
        }
        let source = wrapper(&desc, &image);
        for n in 0..source.len() {
            assert!(RiscvBootImage::from_wrapper(&source[..n]).is_err());
        }
        for (offset, value) in [
            (32, 1025),
            (36, u32::MAX),
            (40, u32::MAX),
            (44, 1024),
            (48, 1024),
            (52, u32::MAX),
        ] {
            let mut invalid = desc.clone();
            put(&mut invalid, offset, value);
            assert!(RiscvBootImage::from_parts(&image, &invalid).is_err());
        }
    }
    for version in [0, 1, 4, 8, u32::MAX] {
        let mut desc = descriptor(7, 0);
        put(&mut desc, 0, version);
        assert!(matches!(
            RiscvBootImage::from_parts(&image, &desc),
            Err(LayoutError::Unsupported)
        ));
    }
    let mut desc = descriptor(7, 0);
    put(&mut desc, 92, u32::MAX);
    assert!(RiscvBootImage::from_parts(&image, &desc).is_err());
    assert!(RiscvBootImage::from_wrapper(&image).is_err());
    assert!(RiscvBootImage::from_parts(&[], &descriptor(5, 0)).is_err());
}

#[test]
fn riscv_wrapper_offsets_are_explicit_and_rounded_bin_size_is_not_file_length() {
    let image = vec![0; 1103];
    let source = wrapper(&descriptor(5, 0), &image);
    assert!(RiscvBootImage::from_wrapper(&source).is_ok());
    for (offset, value) in [
        (0, 0),
        (4, 2),
        (12, 0),
        (12, 109),
        (16, 23),
        (16, u32::MAX),
        (20, 0),
        (20, u32::MAX),
    ] {
        let mut invalid = source.clone();
        put(&mut invalid, offset, value);
        assert!(
            RiscvBootImage::from_wrapper(&invalid).is_err(),
            "offset {offset}"
        );
    }
}
