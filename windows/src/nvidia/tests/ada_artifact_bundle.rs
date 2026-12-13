#[path = "support/ada_artifacts.rs"]
mod fixture;
use nv_win_core::gpu::ada_artifacts::{AdaArtifactPlan, ArtifactRole};
use nv_win_core::gpu::ada_wpr::{FramebufferInputs, SysmemBuffers};

#[test]
fn bundle_roles_bind_source_fuses_and_the_handoff() {
    let b = fixture::Bundle::new();
    let original = b.gsp.clone();
    let registers = b.bytes().signature_registers().unwrap();
    assert_eq!(
        (
            registers.booter_load,
            registers.booter_unload,
            registers.scrubber
        ),
        (0x824148, 0x824148, 0x824170)
    );
    let plan = AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false, "620.85.02").unwrap();
    assert_eq!(plan.booter_load().signature_index(), 1);
    assert_eq!(plan.booter_unload().signature_index(), 0);
    assert_eq!(plan.scrubber().signature_index(), 1);
    assert_eq!(plan.bootloader().image(), [0x73; 1103]);
    assert_eq!(plan.payload().sizes().firmware_bytes, 4097);
    let platform = FramebufferInputs {
        fb_size: 6 << 30,
        vga_workspace_offset: None,
        mmu_lock_start: None,
        top_reserved_size: 0,
        frts_size: 1 << 20,
        non_wpr_heap_size: 1 << 20,
        wpr_heap_size: 88 << 20,
        vf_partition_count: 0,
        boost_clocks: false,
        paging_config: 0,
    };
    let addresses = SysmemBuffers {
        metadata: 0x60000000,
        page_tables: 0x10000000,
        bootloader: 0x20000000,
        signature: 0x30000000,
        crash_report: 0x40000000,
    };
    let handoff = plan.handoff(platform, addresses).unwrap();
    assert_eq!(handoff.metadata().size_of_signature, 512);
    assert_eq!(handoff.metadata().size_of_bootloader, 1103);
    assert_eq!(handoff.normal_boot_argument(), addresses.metadata);
    assert!(!handoff.metadata().is_verified());
    assert_eq!(b.gsp, original);
}

#[test]
fn each_malformed_role_reports_the_exact_failing_role() {
    let b = fixture::Bundle::new();
    for role in [
        ArtifactRole::Gsp,
        ArtifactRole::BooterLoad,
        ArtifactRole::BooterUnload,
        ArtifactRole::RiscvBootloader,
        ArtifactRole::Scrubber,
    ] {
        for length in [0, 1, 23] {
            let mut bytes = b.bytes();
            match role {
                ArtifactRole::Gsp => bytes.gsp = &b.gsp[..length],
                ArtifactRole::BooterLoad => bytes.booter_load = &b.booter_load[..length],
                ArtifactRole::BooterUnload => bytes.booter_unload = &b.booter_unload[..length],
                ArtifactRole::RiscvBootloader => {
                    bytes.riscv_bootloader = &b.riscv_bootloader[..length]
                }
                ArtifactRole::Scrubber => bytes.scrubber = &b.scrubber[..length],
            }
            assert_eq!(
                AdaArtifactPlan::parse(bytes, fixture::fuses(), false, "620.85.02")
                    .unwrap_err()
                    .role,
                role
            );
        }
    }
}

#[test]
fn missing_signature_versions_do_not_fall_back_to_zero_fuses() {
    let b = fixture::Bundle::new();
    for role in [
        ArtifactRole::BooterLoad,
        ArtifactRole::BooterUnload,
        ArtifactRole::Scrubber,
    ] {
        let mut fuses = fixture::fuses();
        match role {
            ArtifactRole::BooterLoad => fuses.booter_load = u32::MAX,
            ArtifactRole::BooterUnload => fuses.booter_unload = u32::MAX,
            _ => fuses.scrubber = u32::MAX,
        }
        assert_eq!(
            AdaArtifactPlan::parse(b.bytes(), fuses, false, "620.85.02")
                .unwrap_err()
                .role,
            role
        );
    }
    assert!(AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false, "620.85.02").is_ok());
    let mut invalid = fixture::Bundle::new();
    let meta = u32::from_le_bytes(invalid.booter_load[40..44].try_into().unwrap()) as usize;
    invalid.booter_load[meta + 8..meta + 12].fill(0); // Invalid UCODE id must not become a register read.
    assert_eq!(
        invalid.bytes().signature_registers().unwrap_err().role,
        ArtifactRole::BooterLoad
    );
}

#[test]
fn unsupported_signature_mode_fails_at_the_gsp_role() {
    let b = fixture::Bundle::new();
    assert_eq!(
        AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), true, "620.85.02")
            .unwrap_err()
            .role,
        ArtifactRole::Gsp
    );
}

#[test]
fn raw_riscv_and_wrong_role_containers_are_not_accepted() {
    let b = fixture::Bundle::new();
    let mut bytes = b.bytes();
    bytes.gsp = &b.booter_load;
    assert_eq!(
        AdaArtifactPlan::parse(bytes, fixture::fuses(), false, "620.85.02")
            .unwrap_err()
            .role,
        ArtifactRole::Gsp
    );
    let mut bytes = b.bytes();
    bytes.riscv_bootloader = &[0x73; 1103];
    assert_eq!(
        AdaArtifactPlan::parse(bytes, fixture::fuses(), false, "620.85.02")
            .unwrap_err()
            .role,
        ArtifactRole::RiscvBootloader
    );
}

#[test]
fn release_mismatch_precedes_other_artifact_failures() {
    use nv_win_core::gpu::{ada_artifacts::ArtifactParseCause, gsp_image::ImageError};
    let mut b = fixture::Bundle::new();
    b.booter_load.clear();
    for expected in ["", "620.85.01", "621.47", "620.85.02\0", "620.85"] {
        let e = AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false, expected).unwrap_err();
        assert_eq!(e.role, ArtifactRole::Gsp);
        assert_eq!(
            e.cause,
            ArtifactParseCause::Container(ImageError::ReleaseMismatch)
        );
    }
}

#[test]
fn duplicate_selected_sections_rejected_even_when_identical() {
    use nv_win_core::gpu::{ada_artifacts::ArtifactParseCause, gsp_image::ImageError};
    for i in 1..=3 {
        let mut b = fixture::Bundle::new();
        let offset = u64::from_le_bytes(b.gsp[40..48].try_into().unwrap()) as usize + 64 * i;
        b.gsp.extend_from_within(offset..offset + 64);
        b.gsp[60..62].copy_from_slice(&6u16.to_le_bytes());
        let e =
            AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false, "620.85.02").unwrap_err();
        assert_eq!(
            e.cause,
            ArtifactParseCause::Container(ImageError::DuplicateSection)
        );
    }
}

#[test]
fn release_requires_one_final_nul_and_no_hidden_suffix() {
    let b = fixture::Bundle::new();
    for ending in [b'1', 0xff, 0x20] {
        let mut malformed = b.gsp.clone();
        let start = malformed
            .windows(10)
            .position(|s| s == b"620.85.02\0")
            .unwrap();
        malformed[start + 9] = ending;
        let mut bytes = b.bytes();
        bytes.gsp = &malformed;
        assert!(AdaArtifactPlan::parse(bytes, fixture::fuses(), false, "620.85.02").is_err());
        malformed[start + 6] = 0;
        malformed[start + 9] = 0;
        let mut bytes = b.bytes();
        bytes.gsp = &malformed;
        assert!(AdaArtifactPlan::parse(bytes, fixture::fuses(), false, "620.85").is_err());
    }
}

#[test]
fn invalid_name_indices_and_reserved_section_cannot_hide_inputs() {
    for index in [0, 4] {
        let mut b = fixture::Bundle::new();
        let offset = u64::from_le_bytes(b.gsp[40..48].try_into().unwrap()) as usize + 64 * index;
        b.gsp[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false, "620.85.02").is_err());
    }
}

#[test]
fn wrong_sec2_roles_are_rejected_for_both_register_selection_and_planning() {
    let b = fixture::Bundle::new();
    for role in [
        ArtifactRole::BooterLoad,
        ArtifactRole::BooterUnload,
        ArtifactRole::Scrubber,
    ] {
        let mut inputs = b.bytes();
        match role {
            ArtifactRole::BooterLoad => inputs.booter_load = &b.scrubber,
            ArtifactRole::BooterUnload => inputs.booter_unload = &b.scrubber,
            _ => inputs.scrubber = &b.booter_load,
        }
        assert_eq!(inputs.signature_registers().unwrap_err().role, role);
        assert_eq!(
            AdaArtifactPlan::parse(inputs, fixture::fuses(), false, "620.85.02")
                .unwrap_err()
                .role,
            role
        );
    }
}
