use nv_win_abi::NvStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::gsp_boot::PageRun;
use nv_win_core::gpu::gsp_image::GspElfImage;
use nv_win_core::gpu::gsp_payload::{PayloadBuffer, PayloadPlan, PayloadSink};
#[path = "support/gsp_elf.rs"]
mod fixture;

#[derive(Default)]
struct Sink {
    buffers: [Vec<u8>; 4],
    calls: usize,
    fail_at: Option<usize>,
}
impl PayloadSink for Sink {
    fn write(&mut self, buffer: PayloadBuffer, offset: u64, bytes: &[u8]) -> Result<(), NvStatus> {
        if self.fail_at == Some(self.calls) {
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        }
        self.calls += 1;
        let target = &mut self.buffers[buffer as usize];
        let start = usize::try_from(offset).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        let end = start
            .checked_add(bytes.len())
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        target.resize(end.max(target.len()), 0xff);
        target[start..end].copy_from_slice(bytes);
        Ok(())
    }
}
fn entry(table: &[u8], index: usize) -> u64 {
    u64::from_le_bytes(table[index * 8..index * 8 + 8].try_into().unwrap())
}

#[test]
fn ada_sections_prepare_exact_tables_data_signature_and_zero_padding() {
    let image = vec![0x5a; 8193];
    let signature = vec![0xa5; 257];
    let elf = fixture::build(&image, &signature, b"620.85.01\0", ".fwsignature_ad10x");
    let original = elf.clone();
    let plan = PayloadPlan::parse(&elf, ArchFamily::Ada, false).unwrap();
    let mut sink = Sink::default();
    let sizes = plan
        .write(
            0x10_0000,
            &[PageRun::new(0x20_0000, 4096), PageRun::new(0x40_0000, 8192)],
            &mut [0xff; 4096],
            &mut sink,
        )
        .unwrap();
    assert_eq!(
        (sizes.page_table_bytes, sizes.firmware_alloc_bytes),
        (12288, 12288)
    );
    assert_eq!(
        (sizes.signature_bytes, sizes.signature_alloc_bytes),
        (257, 512)
    );
    let [tables, data, sig, crash] = &sink.buffers;
    assert_eq!(entry(tables, 0), 0x10_1000);
    assert_eq!(entry(&tables[4096..], 0), 0x10_2000);
    assert_eq!(
        (0..4)
            .map(|i| entry(&tables[8192..], i))
            .collect::<Vec<_>>(),
        [0x20_0000, 0x40_0000, 0x40_1000, 0]
    );
    assert_eq!(&data[..image.len()], &image);
    assert!(data[image.len()..].iter().all(|b| *b == 0));
    assert_eq!(&sig[..signature.len()], &signature);
    assert!(sig[signature.len()..].iter().all(|b| *b == 0));
    assert_eq!(crash, &vec![0; 4096]);
    assert_eq!(elf, original);
    assert!(PayloadPlan::parse(&elf, ArchFamily::Turing, false).is_err());
}

#[test]
fn data_crosses_a_second_leaf_table_and_exact_alignment_needs_no_padding_write() {
    let image = vec![0x71; 513 * 4096];
    let signature = [0x32; 256];
    let plan = PayloadPlan::from_sections(GspElfImage {
        fw_image: &image,
        signature: &signature,
        fw_version: b"fixture",
    })
    .unwrap();
    let mut sink = Sink::default();
    plan.write(
        0x10_0000,
        &[
            PageRun::new(0x80_0000, 512 * 4096),
            PageRun::new(0x100_0000, 4096),
        ],
        &mut [0; 4096],
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.calls, 7); // Four PT pages + data + signature + crash, no padding.
    assert_eq!(entry(&sink.buffers[0][4096..], 1), 0x10_3000);
    assert_eq!(entry(&sink.buffers[0][8192..], 511), 0x80_0000 + 511 * 4096);
    assert_eq!(entry(&sink.buffers[0][12288..], 0), 0x100_0000);
    assert_eq!(entry(&sink.buffers[0][12288..], 1), 0);
    assert_eq!(sink.buffers[1], image);
    assert_eq!(sink.buffers[2], signature);
}

#[test]
fn invalid_address_geometry_fails_before_any_destination_is_written() {
    let plan = PayloadPlan::from_sections(GspElfImage {
        fw_image: &[1],
        signature: &[2],
        fw_version: b"fixture",
    })
    .unwrap();
    let bad_runs = [
        vec![],
        vec![PageRun::new(1, 4096)],
        vec![PageRun::new(0x1000, 4095)],
        vec![PageRun::new(!4095_u64, 8192)],
        vec![PageRun::new(0, !4095_u64), PageRun::new(0x1000, 4096)],
    ];
    for runs in bad_runs {
        let mut sink = Sink::default();
        assert_eq!(
            plan.write(0x1000, &runs, &mut [0; 4096], &mut sink),
            Err(NvStatus::INVALID_ARGUMENT)
        );
        assert_eq!(sink.calls, 0);
    }
    for base in [1, !4095_u64] {
        let mut sink = Sink::default();
        assert!(plan
            .write(
                base,
                &[PageRun::new(0x10_0000, 4096)],
                &mut [0; 4096],
                &mut sink
            )
            .is_err());
        assert_eq!(sink.calls, 0);
    }
    let mut sink = Sink::default();
    assert!(plan
        .write(
            0x1000,
            &[PageRun::new(0x10_0000, 4096)],
            &mut [0; 4095],
            &mut sink
        )
        .is_err());
    assert_eq!(sink.calls, 0);
}

#[test]
fn every_destination_failure_propagates_and_the_immutable_plan_can_be_retried() {
    let plan = PayloadPlan::from_sections(GspElfImage {
        fw_image: &[1; 33],
        signature: &[2; 33],
        fw_version: b"fixture",
    })
    .unwrap();
    for fail_at in 0..8 {
        let mut sink = Sink {
            fail_at: Some(fail_at),
            ..Default::default()
        };
        assert_eq!(
            plan.write(
                0x1000,
                &[PageRun::new(0x10_0000, 4096)],
                &mut [0; 4096],
                &mut sink
            ),
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        );
        assert_eq!(sink.calls, fail_at);
    }
    let mut sink = Sink::default();
    assert!(plan
        .write(
            0x1000,
            &[PageRun::new(0x10_0000, 4096)],
            &mut [0; 4096],
            &mut sink
        )
        .is_ok());
    assert_eq!(sink.calls, 8);
}

#[test]
fn empty_sections_and_truncated_elf_do_not_form_a_plan() {
    for sections in [
        GspElfImage {
            fw_image: &[],
            signature: &[1],
            fw_version: b"fixture",
        },
        GspElfImage {
            fw_image: &[1],
            signature: &[],
            fw_version: b"fixture",
        },
        GspElfImage {
            fw_image: &[1],
            signature: &[2],
            fw_version: &[],
        },
    ] {
        assert!(PayloadPlan::from_sections(sections).is_err());
    }
    let elf = fixture::build(&[1; 33], &[2; 257], b"fixture\0", ".fwsignature_ad10x");
    for length in 0..elf.len() {
        assert!(PayloadPlan::parse(&elf[..length], ArchFamily::Ada, false).is_err());
    }
}
