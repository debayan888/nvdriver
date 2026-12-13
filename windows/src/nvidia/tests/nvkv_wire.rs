use nv_win_core::gpu::nvkv::{Decoder, Entry, Error, Value, Width, Writer};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|value| format!("{value:02x}")).collect()
}

#[test]
fn encoder_and_decoder_match_63_native_nvidia_source_vectors() {
    let fixture = include_str!("fixtures/nvkv-source-vectors.txt");
    let mut checked = 0;
    for line in fixture.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<_> = line.split('|').collect();
        assert_eq!(fields.len(), 7);
        let mode: u8 = fields[0].parse().unwrap();
        let key: u16 = fields[1].parse().unwrap();
        let index: u16 = fields[2].parse().unwrap();
        let count: usize = fields[3].parse().unwrap();
        let (words, remainder) = fields[4].as_bytes().as_chunks::<16>();
        assert!(remainder.is_empty());
        let values: Vec<_> = words
            .iter()
            .map(|word| u64::from_str_radix(core::str::from_utf8(word).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(values.len(), count);
        let v32: Vec<_> = values.iter().map(|value| *value as u32).collect();
        let v8: Vec<_> = values.iter().map(|value| *value as u8).collect();
        let mut output = [0xa5; 512];
        let mut writer = Writer::new(&mut output);
        match mode {
            0 => writer.u32(key, index, v32[0]),
            1 => writer.sequence32(key, index, &v32),
            2 => writer.sequence64(key, index, &values),
            3 => writer.array8(key, index, &v8),
            4 => writer.array32(key, index, &v32),
            5 => writer.array64(key, index, &values),
            _ => panic!("unknown fixture opcode"),
        }
        .unwrap();
        assert_eq!(
            hex(writer.encoded()),
            fields[5],
            "encoded opcode {mode}, count {count}"
        );
        let mut decoder = Decoder::new(writer.encoded()).unwrap();
        let mut events = String::new();
        while let Some(entry) = decoder.next_entry().unwrap() {
            let (width, bytes) = match entry.value {
                Value::U32(value) => (4, value.to_le_bytes().to_vec()),
                Value::U64(value) => (8, value.to_le_bytes().to_vec()),
                Value::Array { width, bytes } => (
                    match width {
                        Width::U8 => 1,
                        Width::U32 => 4,
                        Width::U64 => 8,
                    },
                    bytes.to_vec(),
                ),
            };
            events.push_str(&format!(
                "{:x}:{:x}:{width}:{};",
                entry.index,
                entry.key,
                hex(&bytes)
            ));
        }
        assert_eq!(events, fields[6], "decoded opcode {mode}, count {count}");
        checked += 1;
    }
    assert_eq!(checked, 63);
}

#[test]
fn immediate_and_sequential_values_match_the_documented_word_layout() {
    let mut bytes = [0xa5; 80];
    let mut writer = Writer::new(&mut bytes);
    writer.u32(0x1234, 0xabc, 0xdeadbeef).unwrap();
    writer
        .sequence32(0x100, 1, &[0x11223344, 0x55667788, 0x99aabbcc])
        .unwrap();
    writer
        .sequence64(0xffff, 0, &[0x100000000, u64::MAX])
        .unwrap();
    let encoded = writer.encoded();
    assert_eq!(&encoded[..8], &0xdeadbeef_0abc1234u64.to_le_bytes());
    assert_eq!(&encoded[8..16], &0x00000003_10010100u64.to_le_bytes());
    assert_eq!(&encoded[28..32], &[0; 4]);
    let mut decoder = Decoder::new(encoded).unwrap();
    for expected in [
        Entry {
            key: 0x1234,
            index: 0xabc,
            value: Value::U32(0xdeadbeef),
        },
        Entry {
            key: 0x100,
            index: 1,
            value: Value::U32(0x11223344),
        },
        Entry {
            key: 0x101,
            index: 1,
            value: Value::U32(0x55667788),
        },
        Entry {
            key: 0x102,
            index: 1,
            value: Value::U32(0x99aabbcc),
        },
        Entry {
            key: 0xffff,
            index: 0,
            value: Value::U64(0x100000000),
        },
        Entry {
            key: 0x10000,
            index: 0,
            value: Value::U64(u64::MAX),
        },
    ] {
        assert_eq!(decoder.next_entry(), Ok(Some(expected)));
    }
    assert_eq!(decoder.next_entry(), Ok(None));
}

#[test]
fn arrays_retain_width_and_count_and_ignore_padding() {
    let mut bytes = [0xa5; 80];
    let mut writer = Writer::new(&mut bytes);
    writer.array8(1, 0, &[1, 2, 3]).unwrap();
    writer.array32(2, 0, &[0x12345678]).unwrap();
    writer.array64(3, 0, &[0xfedcba9876543210]).unwrap();
    writer.array8(4, 0, &[]).unwrap();
    let mut encoded = writer.encoded().to_vec();
    assert_eq!(&encoded[11..16], &[0; 5]);
    encoded[11..16].fill(0xff); // decoder intentionally ignores native padding
    let mut decoder = Decoder::new(&encoded).unwrap();
    assert_eq!(
        decoder.next_entry().unwrap().unwrap().value,
        Value::Array {
            width: Width::U8,
            bytes: &[1, 2, 3]
        }
    );
    assert_eq!(
        decoder.next_entry().unwrap().unwrap().value,
        Value::Array {
            width: Width::U32,
            bytes: &0x12345678u32.to_le_bytes()
        }
    );
    assert_eq!(
        decoder.next_entry().unwrap().unwrap().value,
        Value::Array {
            width: Width::U64,
            bytes: &0xfedcba9876543210u64.to_le_bytes()
        }
    );
    assert_eq!(
        decoder.next_entry().unwrap().unwrap().value,
        Value::Array {
            width: Width::U8,
            bytes: &[]
        }
    );
    assert_eq!(decoder.next_entry(), Ok(None));
}

#[test]
fn failed_encoding_preserves_prior_records_and_unused_bytes() {
    let mut bytes = [0xa5; 24];
    let mut writer = Writer::new(&mut bytes);
    writer.u32(1, 0, 7).unwrap();
    let prior = writer.encoded().to_vec();
    assert_eq!(writer.array64(2, 0, &[1, 2]), Err(Error::BufferTooSmall));
    assert_eq!(writer.encoded(), prior);
    assert_eq!(writer.u32(2, 4096, 8), Err(Error::InvalidIndex));
    assert_eq!(writer.encoded(), prior);
    assert!(bytes[8..].iter().all(|value| *value == 0xa5));
}

#[test]
fn zero_sequences_make_progress_and_unaligned_storage_is_supported() {
    let mut bytes = [0u8; 49];
    let mut writer = Writer::new(&mut bytes[1..]);
    writer.sequence32(1, 0, &[]).unwrap();
    writer.sequence64(2, 0, &[]).unwrap();
    writer.sequence32(3, 0, &[42]).unwrap();
    let mut decoder = Decoder::new(writer.encoded()).unwrap();
    assert_eq!(decoder.next_entry().unwrap().unwrap().value, Value::U32(42));
    assert_eq!(decoder.next_entry(), Ok(None));
    assert!(Decoder::new(&[0; 7]).is_err());
}

#[test]
fn corrupt_counts_and_opcodes_fail_once_without_panics() {
    for opcode in 1..16u64 {
        let instruction = (u64::from(u32::MAX) << 32) | (opcode << 28);
        let bytes = instruction.to_le_bytes();
        let mut decoder = Decoder::new(&bytes).unwrap();
        assert!(decoder.next_entry().is_err());
        assert_eq!(decoder.next_entry(), Ok(None));
    }
    let mut seed = 0x62004050u64;
    for _ in 0..4096 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let bytes = seed.to_le_bytes();
        let mut decoder = Decoder::new(&bytes).unwrap();
        let _ = decoder.next_entry();
        assert_eq!(decoder.next_entry(), Ok(None));
    }
}
