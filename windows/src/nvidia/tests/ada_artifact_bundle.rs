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
        (0x824148, 0x824148, 0x824148)
    );
    let plan = AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false).unwrap();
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
                AdaArtifactPlan::parse(bytes, fixture::fuses(), false)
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
            AdaArtifactPlan::parse(b.bytes(), fuses, false)
                .unwrap_err()
                .role,
            role
        );
    }
    assert!(AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), false).is_ok());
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
        AdaArtifactPlan::parse(b.bytes(), fixture::fuses(), true)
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
        AdaArtifactPlan::parse(bytes, fixture::fuses(), false)
            .unwrap_err()
            .role,
        ArtifactRole::Gsp
    );
    let mut bytes = b.bytes();
    bytes.riscv_bootloader = &[0x73; 1103];
    assert_eq!(
        AdaArtifactPlan::parse(bytes, fixture::fuses(), false)
            .unwrap_err()
            .role,
        ArtifactRole::RiscvBootloader
    );
}
