//! Host-only metadata/layout comparison; no GPU or firmware instructions run.
mod boot_fixture;
mod fixture;
mod native_layout;
use linux_ref::gpu::gsp_boot as reference;
use std::process::Command;
use windows_port::gpu::ada_wpr::{AdaWprPlan, FramebufferInputs, SysmemBuffers};
use windows_port::gpu::boot_artifacts::RiscvBootImage;
use windows_port::gpu::chip_arch::ArchFamily;
use windows_port::gpu::gsp_payload::PayloadPlan;

fn main() {
    let native = std::env::args().nth(1).expect("native oracle path");
    let result = Command::new(&native).arg("--layout").output().unwrap();
    assert!(result.status.success());
    let actual = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|value| value.parse::<usize>().unwrap())
        .collect::<Vec<_>>();
    let facts = native_layout::facts();
    assert_eq!(facts, actual);
    let result = Command::new(&native).arg("--pattern").output().unwrap();
    assert!(result.status.success());
    assert_eq!(native_layout::pattern(), result.stdout);
    use std::fmt::Write;
    let mut inputs = String::new();
    let mut traces = String::new();
    let mut scenarios = 0;
    let mut linux_comparisons = 0;
    for fb_size in [256_u64 << 20, 6 << 30, 8 << 30, 48 << 30] {
        for vga in [None, Some(0), Some(fb_size - 0x54321), Some(fb_size)] {
            for cap in [None, Some(fb_size - 0x213456)] {
                for margin in [0, 0x21123] {
                    for (fw_bytes, boot_bytes, sig_bytes) in
                        [(4097, 1103, 257), (0x11000, 8193, 384)]
                    {
                        for vf in [0, 1, 32] {
                            let fw = vec![0x51; fw_bytes];
                            let signature = vec![0x62; sig_bytes];
                            let elf = fixture::build(
                                &fw,
                                &signature,
                                b"620.85.02\0",
                                ".fwsignature_ad10x",
                            );
                            let payload = PayloadPlan::parse(&elf, ArchFamily::Ada, false).unwrap();
                            let boot_image = vec![0x73; boot_bytes];
                            let desc = boot_fixture::descriptor(5, 0);
                            let bootloader =
                                RiscvBootImage::from_parts(&boot_image, &desc).unwrap();
                            let p = FramebufferInputs {
                                fb_size,
                                vga_workspace_offset: vga,
                                mmu_lock_start: cap,
                                top_reserved_size: margin,
                                frts_size: 1 << 20,
                                non_wpr_heap_size: 0x100001,
                                wpr_heap_size: 88 << 20,
                                vf_partition_count: vf,
                                boost_clocks: scenarios % 2 == 0,
                                paging_config: 0x8123,
                            };
                            let addresses = SysmemBuffers {
                                metadata: 0x60000000,
                                page_tables: 0x10000000,
                                bootloader: 0x20000000,
                                signature: 0x30000000,
                                crash_report: 0x40000000,
                            };
                            let plan =
                                AdaWprPlan::new(p, &payload, &bootloader, addresses).unwrap();
                            let mut bytes = [0xa5; 272];
                            plan.write_metadata(&mut bytes).unwrap();
                            assert_eq!(&bytes[256..], &[0xa5; 16]);
                            let m = plan.metadata();
                            let addr = ((m.frts_offset >> 12) as u32) << 4;
                            for scratch in [0, 65535, 65536, 0x10203040] {
                                for high in [0, 15, 16, 0x100007] {
                                    for low in [0, addr, addr | 15, addr + 16, addr - 16] {
                                        writeln!(
                                            inputs,
                                            "{} {scratch} {high} {low}",
                                            m.frts_offset
                                        )
                                        .unwrap();
                                        let mut values = [scratch, high, low].into_iter();
                                        let result =
                                            plan.frts_region().check_completion(|register| {
                                                write!(traces, "{register:x} ").unwrap();
                                                Ok(values.next().unwrap())
                                            });
                                        writeln!(traces, "{}", u8::from(result.is_ok())).unwrap();
                                    }
                                }
                            }
                            let values = [
                                fb_size,
                                u64::from(vga.is_some()),
                                vga.unwrap_or(0),
                                u64::from(cap.is_some()),
                                cap.unwrap_or(0),
                                margin,
                                p.frts_size,
                                p.non_wpr_heap_size,
                                p.wpr_heap_size,
                                fw_bytes as u64,
                                boot_bytes as u64,
                                u64::from(vf),
                                u64::from(p.boost_clocks),
                                u64::from(p.paging_config),
                                addresses.page_tables,
                                addresses.bootloader,
                                addresses.signature,
                                m.size_of_signature,
                                addresses.crash_report,
                                4096,
                                512,
                                128,
                                0,
                            ];
                            let result = Command::new(&native)
                                .args(values.iter().map(u64::to_string))
                                .output()
                                .unwrap();
                            assert!(result.status.success(), "native oracle failed");
                            assert_eq!(&bytes[..256], result.stdout, "scenario {scenarios}");
                            if vf != 1 {
                                let input = reference::Tu102WprInputs {
                                    fb_size,
                                    vga_workspace_offset: vga,
                                    fb_cap_offset: cap,
                                    top_reserved_size: margin,
                                    frts_size: p.frts_size,
                                    sysmem_addr_of_radix3_elf: addresses.page_tables,
                                    size_of_radix3_elf: fw_bytes as u64,
                                    sysmem_addr_of_bootloader: addresses.bootloader,
                                    size_of_bootloader: boot_bytes as u64,
                                    bootloader_code_offset: 512,
                                    bootloader_data_offset: 128,
                                    bootloader_manifest_offset: 0,
                                    sysmem_addr_of_signature: addresses.signature,
                                    size_of_signature: m.size_of_signature,
                                    non_wpr_heap_size: p.non_wpr_heap_size,
                                    gsp_fw_heap_size: p.wpr_heap_size,
                                    sysmem_addr_of_crash_report: addresses.crash_report,
                                    size_of_crash_report: 4096,
                                    vgpu_host: vf == 32,
                                    boost_clocks: p.boost_clocks,
                                };
                                let mut expected = reference::init_wpr_meta_tu102(&input).unwrap();
                                // Linux's input API lacks this resolved platform field.
                                // Public C assigns it, and the native comparison above verifies it.
                                expected.paging_config = p.paging_config;
                                let mut output = [0; 256];
                                expected.write_le_bytes(&mut output).unwrap();
                                assert_eq!(&bytes[..256], output);
                                linux_comparisons += 1;
                            }
                            assert_eq!(m.verified, 0);
                            scenarios += 1;
                        }
                    }
                }
            }
        }
    }
    std::fs::write("frts-input", inputs).unwrap();
    let result = Command::new("./frts")
        .stdin(std::fs::File::open("frts-input").unwrap())
        .output()
        .unwrap();
    assert!(result.status.success());
    let native_traces = String::from_utf8(result.stdout).unwrap();
    let comparisons = traces.lines().count();
    assert_eq!(comparisons, native_traces.lines().count());
    for (i, (rust, reference)) in traces.lines().zip(native_traces.lines()).enumerate() {
        assert_eq!(rust, reference, "FRTS case {i}");
    }
    println!("{{\"frts_completion_traces\":{comparisons},\"passed\":true,\"native_geometry_and_metadata_comparisons\":{scenarios},\"linux_metadata_comparisons_with_explicit_paging\":{linux_comparisons},\"metadata_layout_facts\":{},\"complete_pattern_serializations\":1}}",facts.len());
}
