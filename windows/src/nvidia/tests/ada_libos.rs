use nv_win_core::gpu::{ada_libos::*, gsp_boot::PageRun};

fn runs() -> [PageRun; LOG_COUNT] {
    std::array::from_fn(|i| {
        PageRun::new(
            0x1_0000_0000 + (i as u64) * 0x100000,
            LOGS[i].allocation_bytes() as u64,
        )
    })
}
fn plan(oom: bool) -> AdaLibos {
    AdaLibos::new(
        PageRun::new(4096, 4096),
        runs(),
        PageRun::new(8192, 4096),
        oom.then_some(PageRun::new(12288, 16384)),
    )
    .unwrap()
}
fn word(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

#[test]
fn every_log_page_resolves_and_unused_entries_are_clean() {
    let p = plan(false);
    for (i, run) in runs().iter().enumerate() {
        let mut out = vec![0xa5; run.bytes as usize];
        p.prepare_log(i, &mut out).unwrap();
        if matches!(i, 0..=3 | 6) {
            for level in 0..3 {
                let count = if level == 2 { LOGS[i].bytes / PAGE } else { 1 };
                let table = &out[level * PAGE..(level + 1) * PAGE];
                for n in 0..count {
                    assert_eq!(
                        word(&table[n * 8..]),
                        run.dma + ((level + 1 + n) * PAGE) as u64
                    );
                }
                assert!(table[count * 8..].iter().all(|b| *b == 0));
            }
        }
        assert!(out[out.len() - LOGS[i].bytes..].iter().all(|b| *b == 0));
    }
}

#[test]
fn disabled_logging_keeps_addresses_and_rmargs() {
    let mut out = [0xa5; PAGE];
    for oom in [true, false] {
        plan(oom).write_table(false, &mut out).unwrap();
        for (i, run) in runs().iter().enumerate() {
            assert_eq!(word(&out[32 * i + 8..]), run.dma);
            assert_eq!(word(&out[32 * i + 16..]), 0);
        }
        assert_eq!(&out[256..264], b"SGRAMR\0\0");
        assert_eq!(word(&out[264..]), 8192);
        assert_eq!(word(&out[272..]), 4096);
        if oom {
            assert_eq!(&out[288..296], b"TPRMOO\0\0");
        }
        assert!(out[if oom { 320 } else { 288 }..].iter().all(|b| *b == 0));
    }
}

#[test]
fn invalid_lengths_and_indices_preserve_output() {
    let p = plan(false);
    let mut out = [0xa5; PAGE + 1];
    for size in [0, PAGE - 1, PAGE + 1] {
        assert!(p.write_table(true, &mut out[..size]).is_err());
        assert!(p.prepare_log(0, &mut out[..size]).is_err());
    }
    assert!(p.prepare_log(usize::MAX, &mut out).is_err());
    assert_eq!(out, [0xa5; PAGE + 1]);
}

#[test]
fn refuses_bad_geometry_and_aliases_including_last_page() {
    let table = PageRun::new(4096, 4096);
    let rm = PageRun::new(8192, 4096);
    for i in 0..8 {
        let mut logs = runs();
        for dma in [0, 1, 4096, 8192, u64::MAX - 4095, runs()[(i + 1) % 8].dma] {
            logs[i].dma = dma;
            assert!(AdaLibos::new(table, logs, rm, None).is_err());
        }
        logs = runs();
        let last = logs[i].dma + logs[i].bytes - 4096;
        assert!(AdaLibos::new(table, logs, rm, Some(PageRun::new(last, 16384))).is_err());
        logs[i].bytes -= 1;
        assert!(AdaLibos::new(table, logs, rm, None).is_err());
    }
    assert!(AdaLibos::new(table, runs(), table, None).is_err());
}
