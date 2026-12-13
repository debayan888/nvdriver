use nv_win_abi::NvStatus;
use nv_win_core::gpu::ada_wpr::{AdaWprPlan, FramebufferInputs, SysmemBuffers};
use nv_win_core::gpu::boot_artifacts::RiscvBootImage;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::gsp_boot::PageRun;
use nv_win_core::gpu::gsp_payload::{PayloadBuffer, PayloadPlan, PayloadSink};
#[path = "support/boot_artifacts.rs"]
#[allow(dead_code)] // Shared fixtures also serve the Booter integration suite.
mod boot;
#[path = "support/gsp_elf.rs"]
mod elf;

struct Fixtures {
    elf: Vec<u8>,
    image: Vec<u8>,
    descriptor: Vec<u8>,
}
impl Fixtures {
    fn new() -> Self {
        Self {
            elf: elf::build(
                &vec![0x51; 0x11000],
                &[0x62; 257],
                b"620.85.02\0",
                ".fwsignature_ad10x",
            ),
            image: vec![0x73; 1103],
            descriptor: boot::descriptor(7, 2),
        }
    }
    fn payload(&self) -> PayloadPlan<'_> {
        PayloadPlan::parse(&self.elf, ArchFamily::Ada, false).unwrap()
    }
    fn bootloader(&self) -> RiscvBootImage<'_> {
        RiscvBootImage::from_parts(&self.image, &self.descriptor).unwrap()
    }
}
fn platform() -> FramebufferInputs {
    FramebufferInputs {
        fb_size: 6 << 30,
        vga_workspace_offset: None,
        mmu_lock_start: None,
        top_reserved_size: 0,
        frts_size: 1 << 20,
        non_wpr_heap_size: 0x10001,
        wpr_heap_size: 128 << 20,
        vf_partition_count: 0,
        boost_clocks: false,
        paging_config: 0,
    }
}
fn addresses() -> SysmemBuffers {
    SysmemBuffers {
        metadata: 0x6000_0000,
        page_tables: 0x1000_0000,
        bootloader: 0x2000_0000,
        signature: 0x3000_0000,
        crash_report: 0x4000_0000,
    }
}
#[derive(Default)]
struct Sink {
    bytes: [Vec<u8>; 4],
    calls: usize,
    fail_at: Option<usize>,
}
impl PayloadSink for Sink {
    fn write(&mut self, buffer: PayloadBuffer, offset: u64, bytes: &[u8]) -> Result<(), NvStatus> {
        if self.fail_at == Some(self.calls) {
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        }
        self.calls += 1;
        let target = &mut self.bytes[buffer as usize];
        let start = offset as usize;
        target.resize(target.len().max(start + bytes.len()), 0xa5);
        target[start..start + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }
}

#[test]
fn handoff_binds_actual_artifact_sizes_addresses_and_prepared_bytes() {
    let f = Fixtures::new();
    let original = f.elf.clone();
    let payload = f.payload();
    let loader = f.bootloader();
    let plan = AdaWprPlan::new(platform(), &payload, &loader, addresses()).unwrap();
    let m = plan.metadata();
    assert_eq!(
        (m.fb_size, m.vga_workspace_offset),
        (0x180000000, 0x17ff00000)
    );
    assert_eq!(
        (m.gsp_fw_wpr_end, m.frts_offset),
        (0x17ff00000, 0x17fe00000)
    );
    assert_eq!(
        (m.boot_bin_offset, m.gsp_fw_offset),
        (0x17fdff000, 0x17fde0000)
    );
    assert_eq!(
        (m.gsp_fw_heap_offset, m.gsp_fw_wpr_start),
        (0x177d00000, 0x177c00000)
    );
    assert_eq!(m.non_wpr_heap_offset, 0x177b00000);
    assert_eq!(
        (
            m.size_of_bootloader,
            m.size_of_radix3_elf,
            m.size_of_signature
        ),
        (1103, 0x11000, 512)
    );
    assert_eq!(
        (
            m.bootloader_code_offset,
            m.bootloader_data_offset,
            m.bootloader_manifest_offset
        ),
        (512, 128, 0)
    );
    assert_eq!((m.verified, m.boot_count, m.flags), (0, 0, 0));
    assert!(!m.is_verified());
    assert_eq!(plan.normal_boot_argument(), addresses().metadata);
    let mut output = [0xa5; 272];
    assert_eq!(plan.write_metadata(&mut output).unwrap(), 256);
    assert_eq!(&output[256..], &[0xa5; 16]);
    assert_eq!(
        u64::from_le_bytes(output[16..24].try_into().unwrap()),
        addresses().page_tables
    );
    let mut image = vec![0xa5; 4112];
    assert_eq!(plan.write_bootloader(&mut image).unwrap(), 4096);
    assert_eq!(&image[..1103], f.image);
    assert!(image[1103..4096].iter().all(|v| *v == 0));
    assert_eq!(&image[4096..], &[0xa5; 16]);
    let mut sink = Sink::default();
    plan.write_payload(
        &[PageRun::new(0x5000_0000, 0x11000)],
        &mut [0; 4096],
        &mut sink,
    )
    .unwrap();
    assert_eq!(
        u64::from_le_bytes(sink.bytes[0][..8].try_into().unwrap()),
        addresses().page_tables + 4096
    );
    assert_eq!(sink.bytes[1], vec![0x51; 0x11000]);
    assert_eq!(&sink.bytes[2][..257], &[0x62; 257]);
    assert_eq!(&sink.bytes[2][257..], &[0; 255]);
    assert_eq!(sink.bytes[3], vec![0; 4096]);
    assert_eq!(f.elf, original);
}

#[test]
fn vga_mmu_cap_and_recovery_margin_follow_top_down_order() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    let mut p = platform();
    p.vga_workspace_offset = Some(0); // Legacy workspace relocated to final 128 KiB.
    p.mmu_lock_start = Some(p.fb_size - 0x345678);
    p.top_reserved_size = 0x21001;
    p.vf_partition_count = 1;
    p.boost_clocks = true;
    p.paging_config = 0x9137;
    let plan = AdaWprPlan::new(p, &payload, &loader, addresses()).unwrap();
    let m = plan.metadata();
    assert_eq!(m.vga_workspace_offset, p.fb_size - 0x20000);
    assert_eq!(
        m.gsp_fw_wpr_end,
        (p.fb_size - 0x345678 - 0x21001) & !0x1ffff
    );
    assert_eq!(
        (m.gsp_fw_heap_vf_partition_count, m.flags, m.paging_config),
        (1, 1, 0x9137)
    );
    assert!(m.gsp_fw_rsvd_start < m.gsp_fw_wpr_start && m.gsp_fw_wpr_start < m.gsp_fw_heap_offset);
    assert!(m.gsp_fw_heap_offset < m.gsp_fw_offset && m.gsp_fw_offset < m.boot_bin_offset);
    assert!(m.boot_bin_offset + m.size_of_bootloader <= m.frts_offset);
    assert_eq!(m.frts_offset + m.frts_size, m.gsp_fw_wpr_end);
}

#[test]
fn invalid_platform_arithmetic_fails_without_a_partial_plan() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    for index in 0..10 {
        let mut p = platform();
        match index {
            0 => p.fb_size = 0,
            1 => p.fb_size = 1 << 19,
            2 => p.fb_size += 1,
            3 => p.vga_workspace_offset = Some(p.fb_size + 1),
            4 => p.top_reserved_size = u64::MAX,
            5 => p.frts_size = u64::MAX,
            6 => p.non_wpr_heap_size = u64::MAX,
            7 => p.wpr_heap_size = u64::MAX,
            8 => p.wpr_heap_size = 0,
            _ => p.mmu_lock_start = Some(0),
        }
        assert!(
            AdaWprPlan::new(p, &payload, &loader, addresses()).is_err(),
            "case {index}"
        );
    }
    assert!(AdaWprPlan::new(platform(), &payload, &loader, addresses()).is_ok());
}

#[test]
fn sysmem_alignment_overflow_and_allocation_padding_aliases_are_rejected() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    for index in 0..11 {
        let mut a = addresses();
        match index {
            0 => a.page_tables += 1,
            1 => a.bootloader += 256,
            2 => a.signature += 1,
            3 => a.crash_report += 256,
            4 => a.bootloader = a.page_tables,
            5 => a.signature = a.page_tables + 0x2000,
            6 => a.signature = a.bootloader + 3840, // Padding, past the original 1103-byte image.
            7 => a.page_tables = !4095,
            8 => a.crash_report = a.bootloader,
            9 => a.metadata += 256,
            _ => a.metadata = a.page_tables,
        }
        assert!(
            AdaWprPlan::new(platform(), &payload, &loader, a).is_err(),
            "case {index}"
        );
    }
}

#[test]
fn cross_buffer_alias_and_payload_extent_errors_precede_sink_calls() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    let plan = AdaWprPlan::new(platform(), &payload, &loader, addresses()).unwrap();
    let a = addresses();
    let invalid = [
        PageRun::new(a.page_tables, 0x11000),
        PageRun::new(a.bootloader, 0x11000),
        PageRun::new(a.signature, 0x11000),
        PageRun::new(a.crash_report, 0x11000),
        PageRun::new(a.metadata, 0x11000),
        PageRun::new(0x50000001, 0x11000),
        PageRun::new(0x50000000, 0x1000),
        PageRun::new(!4095, 0x11000),
        PageRun::new(0x50000000, 0x11001),
    ];
    for run in invalid {
        let mut sink = Sink::default();
        assert!(plan
            .write_payload(&[run], &mut [0; 4096], &mut sink)
            .is_err());
        assert_eq!(sink.calls, 0);
    }
    let mut output = [0xa5; 255];
    assert!(plan.write_metadata(&mut output).is_err());
    assert_eq!(output, [0xa5; 255]);
    let mut output = [0xa5; 4095];
    assert!(plan.write_bootloader(&mut output).is_err());
    assert_eq!(output, [0xa5; 4095]);
}

#[test]
fn partial_sink_failures_propagate_and_immutable_plan_can_retry() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    let plan = AdaWprPlan::new(platform(), &payload, &loader, addresses()).unwrap();
    let runs = [PageRun::new(0x50000000, 0x11000)];
    let mut reference = Sink::default();
    plan.write_payload(&runs, &mut [0; 4096], &mut reference)
        .unwrap();
    for failure in 0..reference.calls {
        let mut sink = Sink {
            fail_at: Some(failure),
            ..Default::default()
        };
        assert_eq!(
            plan.write_payload(&runs, &mut [0; 4096], &mut sink),
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        );
        assert_eq!(sink.calls, failure);
        let mut retry = Sink::default();
        plan.write_payload(&runs, &mut [0; 4096], &mut retry)
            .unwrap();
        assert_eq!(retry.bytes, reference.bytes);
        assert!(!plan.metadata().is_verified());
    }
}

#[test]
fn ada_handoff_rejects_wrong_reservations_and_unencodable_pages() {
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    let build = |p| AdaWprPlan::new(p, &payload, &loader, addresses());
    let mut p = platform();
    for size in [0, 1, 4096, 0xfffff, 0x100001, 0x200000, u64::MAX] {
        p.frts_size = size;
        assert!(build(p).is_err());
    }
    p.frts_size = 1 << 20;
    p.fb_size = (1 << 40) + (1 << 20);
    let plan = build(p).unwrap();
    assert_eq!(
        plan.frts_region().framebuffer_offset(),
        (1 << 40) - (1 << 20)
    );
    p.fb_size += 1 << 20;
    assert!(build(p).is_err());
}

#[test]
fn frts_completion_stops_at_the_first_failed_or_unreadable_word() {
    use nv_win_core::gpu::ada_wpr::FrtsError;
    let f = Fixtures::new();
    let payload = f.payload();
    let loader = f.bootloader();
    let plan = AdaWprPlan::new(platform(), &payload, &loader, addresses()).unwrap();
    let region = plan.frts_region();
    let registers = [0x1438, 0x1fa828, 0x1fa824];
    let valid = [0xffff, 0x17ff00f, 0x17fe00f];
    for index in 0..3 {
        for fault in [
            Err(NvStatus::INVALID_ARGUMENT),
            Ok(u32::MAX),
            Ok(0xbadf_0123),
        ] {
            let mut calls = 0;
            let result = region.check_completion(|address| {
                assert_eq!(address, registers[calls]);
                let i = calls;
                calls += 1;
                if i == index {
                    fault
                } else {
                    Ok(valid[i])
                }
            });
            assert_eq!(calls, index + 1);
            assert_eq!(
                result,
                Err(FrtsError::Read {
                    register: registers[index],
                    status: fault.err().unwrap_or(NvStatus::INVALID_DATA)
                })
            );
        }
    }
    for (values, expected) in [
        (valid, Ok(())),
        ([0x1234_ffff, 0, 0], Err(FrtsError::Firmware(0x1234))),
        ([0, 15, 0], Err(FrtsError::MissingWpr)),
        (
            [0, 16, 0x17fe010],
            Err(FrtsError::WrongStart {
                expected_page: 0x17fe00,
                observed_page: 0x17fe01,
            }),
        ),
    ] {
        let mut iter = values.into_iter();
        assert_eq!(
            region.check_completion(|_| Ok(iter.next().unwrap())),
            expected
        );
    }
}
