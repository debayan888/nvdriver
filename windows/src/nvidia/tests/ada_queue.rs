use nv_win_core::gpu::{ada_libos::*, ada_queue::*, gsp_boot::PageRun};

const BASE: u64 = 0x1_0000_0000;
fn libos() -> AdaLibos {
    let logs = std::array::from_fn(|i| {
        PageRun::new((i as u64 + 1) * 0x100000, LOGS[i].allocation_bytes() as u64)
    });
    AdaLibos::new(
        PageRun::new(4096, 4096),
        logs,
        PageRun::new(8192, 4096),
        Some(PageRun::new(12288, 16384)),
    )
    .unwrap()
}
fn args() -> NormalArgs {
    NormalArgs {
        gpu_instance: 0xabcdef01,
        paging_config: 0,
        stack: StackPlacement::Default,
        confidential_compute: false,
        secure_ai: false,
    }
}
fn word(s: &[u8]) -> u64 {
    u64::from_le_bytes(s[..8].try_into().unwrap())
}

#[test]
fn maps_self_and_every_fragment_in_logical_order() {
    let lib = libos();
    let runs: Vec<_> = (0..193)
        .rev()
        .map(|n| PageRun::new(BASE + n * 8192, 4096))
        .collect();
    let plan = QueuePlan::new(&lib, &runs).unwrap();
    let mut shared = vec![0xa5; 0xc1000];
    let mut page = [0xa5; 4096];
    plan.prepare(&mut shared, &mut page, args()).unwrap();
    for (i, run) in runs.iter().enumerate() {
        assert_eq!(word(&shared[i * 8..]), run.dma);
    }
    for (i, value) in [2u32, 0x40000, 4096, 63, 4096].into_iter().enumerate() {
        assert_eq!(&shared[4096 + i * 4..4100 + i * 4], &value.to_le_bytes());
    }
    assert!(shared[193 * 8..4096]
        .iter()
        .chain(&shared[4096 + 20..])
        .all(|b| *b == 0));
    assert_eq!(&page[..8], b"GSP \xc8\0\0\0");
    assert_eq!(word(&page[24..]), runs[0].dma);
    assert_eq!(word(&page[32..]), 4096);
    assert_eq!(word(&page[40..]), 0x41000);
    assert_eq!(&page[100..104], &args().gpu_instance.to_le_bytes());
    assert!(page[72..100].iter().chain(&page[104..]).all(|b| *b == 0));
}

#[test]
fn rejects_bad_lengths_and_all_alias_classes() {
    let lib = libos();
    let size = SHARED_BYTES as u64;
    for dma in [
        0,
        1,
        4096,
        8192,
        0x6000,
        0x100000,
        0x382000,
        0x80f000,
        u64::MAX - 4095,
    ] {
        assert!(QueuePlan::new(&lib, &[PageRun::new(dma, size)]).is_err());
    }
    for bytes in [0, 1, size - 4096, size + 4096, size - 1] {
        assert!(QueuePlan::new(&lib, &[PageRun::new(BASE, bytes)]).is_err());
    }
    assert!(QueuePlan::new(&lib, &[]).is_err());
    for offset in [0, 4096, size - 8192, size - 4096] {
        let runs = [
            PageRun::new(BASE, size - 4096),
            PageRun::new(BASE + offset, 4096),
        ];
        assert_eq!(QueuePlan::new(&lib, &runs).is_ok(), offset == size - 4096);
    }
}

#[test]
fn bad_destinations_leave_both_outputs_intact() {
    let lib = libos();
    let runs = [PageRun::new(BASE, SHARED_BYTES as u64)];
    let plan = QueuePlan::new(&lib, &runs).unwrap();
    let mut shared = vec![0x55; SHARED_BYTES + 1];
    let mut page = [0xaa; PAGE + 1];
    for (a, b) in [
        (SHARED_BYTES - 1, PAGE),
        (SHARED_BYTES + 1, PAGE),
        (SHARED_BYTES, PAGE - 1),
        (SHARED_BYTES, PAGE + 1),
    ] {
        assert!(plan
            .prepare(&mut shared[..a], &mut page[..b], args())
            .is_err());
    }
    assert!(shared.iter().all(|b| *b == 0x55));
    assert_eq!(page, [0xaa; PAGE + 1]);
}

#[test]
fn secure_headers_and_paging_stack_are_independent() {
    let lib = libos();
    let runs = [PageRun::new(BASE, SHARED_BYTES as u64)];
    let plan = QueuePlan::new(&lib, &runs).unwrap();
    let mut shared = vec![0; SHARED_BYTES];
    let mut page = [0; PAGE];
    for flags in 0..8 {
        let a = NormalArgs {
            confidential_compute: flags & 1 != 0,
            secure_ai: flags & 2 != 0,
            paging_config: (flags & 4) << 3,
            ..args()
        };
        plan.prepare(&mut shared, &mut page, a).unwrap();
        assert_eq!(word(&page[8..]), if flags & 4 == 0 { 2 } else { 0 });
        assert_eq!(word(&page[16..]), u64::from(flags & 3 != 0));
        assert_eq!(page[48], if flags & 3 != 0 { 40 } else { 24 });
        assert_eq!(word(&shared[192 * 8..]), BASE + 0xc0000);
    }
}
