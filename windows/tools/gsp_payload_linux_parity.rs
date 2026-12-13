//! Synthetic differential corpus only; never opens hardware or executes firmware.
use linux_ref::gpu::{chip_arch::BootId, gsp_rpc::GspAbiVersion, gsp_transport as reference};
use windows_port::gpu::{chip_arch::ArchFamily, gsp_payload as port};
mod fixture;

#[derive(Default)]
struct Capture([Vec<u8>; 4]);
impl Capture {
    fn put(&mut self, index: usize, offset: u64, bytes: &[u8]) {
        let start = usize::try_from(offset).unwrap();
        let end = start.checked_add(bytes.len()).unwrap();
        self.0[index].resize(end.max(self.0[index].len()), 0xff);
        self.0[index][start..end].copy_from_slice(bytes);
    }
}
impl port::PayloadSink for Capture {
    fn write(
        &mut self,
        kind: port::PayloadBuffer,
        offset: u64,
        bytes: &[u8],
    ) -> Result<(), windows_abi::NvStatus> {
        self.put(kind as usize, offset, bytes);
        Ok(())
    }
}
impl reference::GspPayloadSink for Capture {
    fn write(
        &mut self,
        kind: reference::GspPayloadBuffer,
        offset: u64,
        bytes: &[u8],
    ) -> Result<(), linux_abi::NvStatus> {
        let index = match kind {
            reference::GspPayloadBuffer::Radix3 => 0,
            reference::GspPayloadBuffer::Radix3Data => 1,
            reference::GspPayloadBuffer::Signature => 2,
            reference::GspPayloadBuffer::CrashReport => 3,
            reference::GspPayloadBuffer::Bootloader => {
                panic!("optional bootloader is excluded from this comparison")
            }
        };
        self.put(index, offset, bytes);
        Ok(())
    }
}
fn main() {
    let mut scenarios = 0;
    let mut buffers = 0;
    let mut truncations = 0;
    for (arch, boot0, section) in [
        (ArchFamily::Turing, 0x1620_00a1, ".fwsignature_tu10x"),
        (ArchFamily::Ada, 0x1920_00a1, ".fwsignature_ad10x"),
    ] {
        let boot = BootId::from_pmc_boot(boot0, boot0 & !0xffff);
        for (version, abi) in [
            (b"580.178.04\0".as_slice(), GspAbiVersion::R580),
            (b"620.70.06\0".as_slice(), GspAbiVersion::R620),
        ] {
            for image_len in [1_usize, 4095, 4096, 4097, 8193, 512 * 4096 + 1] {
                let image: Vec<u8> = (0..image_len)
                    .map(|i| (i.wrapping_mul(73) ^ (i >> 8)) as u8)
                    .collect();
                for signature_len in [1, 64, 255, 256, 257] {
                    let signature: Vec<u8> = (0..signature_len).map(|i| (i * 43) as u8).collect();
                    let elf = fixture::build(&image, &signature, version, section);
                    let plan = port::PayloadPlan::parse(&elf, arch, false).unwrap();
                    let reference_sizes =
                        reference::boot_payload_sizes(&elf, boot, false, abi).unwrap();
                    let sizes = plan.sizes();
                    assert_eq!(sizes.firmware_bytes, reference_sizes.fwimage_bytes);
                    assert_eq!(
                        sizes.page_table_bytes + sizes.firmware_alloc_bytes,
                        reference_sizes.radix3_total_bytes
                    );
                    assert_eq!(sizes.signature_bytes, reference_sizes.signature_bytes);
                    assert_eq!(
                        sizes.signature_alloc_bytes,
                        reference_sizes.signature_alloc_bytes
                    );
                    for split in [false, true] {
                        let pages = sizes.firmware_alloc_bytes / 4096;
                        let segments = if split && pages > 1 {
                            vec![(0x1000_0000, 4096), (0x3000_0000, (pages - 1) * 4096)]
                        } else {
                            vec![(0x1000_0000, pages * 4096)]
                        };
                        let port_runs: Vec<_> = segments
                            .iter()
                            .map(|(a, b)| windows_port::gpu::gsp_boot::PageRun::new(*a, *b))
                            .collect();
                        let ref_runs: Vec<_> = segments
                            .iter()
                            .map(|(a, b)| linux_ref::gpu::gsp_boot::PageRun::new(*a, *b))
                            .collect();
                        let mut actual = Capture::default();
                        let mut expected = Capture::default();
                        plan.write(0x10_0000, &port_runs, &mut [0xff; 4096], &mut actual)
                            .unwrap();
                        reference::write_boot_payloads(
                            &elf,
                            boot,
                            false,
                            abi,
                            0x10_0000,
                            &ref_runs,
                            &mut [0xff; 4096],
                            &mut expected,
                            None,
                        )
                        .unwrap();
                        for index in 0..4 {
                            assert_eq!(actual.0[index],expected.0[index],"arch={arch:?} image={image_len} sig={signature_len} split={split} buffer={index}");
                            buffers += 1;
                        }
                        scenarios += 1;
                    }
                }
            }
            let elf = fixture::build(&[1; 33], &[2; 64], version, section);
            for length in 0..elf.len() {
                assert!(port::PayloadPlan::parse(&elf[..length], arch, false).is_err());
                assert!(reference::boot_payload_sizes(&elf[..length], boot, false, abi).is_err());
                truncations += 1;
            }
        }
    }
    println!("{{\"passed\":true,\"valid_scenarios\":{scenarios},\"payload_buffer_comparisons\":{buffers},\"rejected_truncations\":{truncations},\"scope\":\"synthetic Linux byte parity only; no Windows/GPU execution\"}}");
}
