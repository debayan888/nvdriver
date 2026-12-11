//! Invented test bytes only; no firmware instructions or signed vendor payload.
pub fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn booter(count: u32, signature_size: u32, seed: u8) -> Vec<u8> {
    let signatures = count as usize * signature_size as usize;
    let patch = 60 + signatures;
    let meta = patch + 8;
    let number = meta + 12;
    let load = number + 4;
    let data = load + 28;
    let mut b = vec![0; data + 4096];
    for (offset, value) in [
        (0, 0x10de),
        (4, 1),
        (8, (data + 4096).next_multiple_of(256) as u32),
        (12, 24),
        (16, data as u32),
        (20, 4096),
        (24, 60),
        (28, signatures as u32),
        (32, patch as u32),
        (36, (patch + 4) as u32),
        (40, meta as u32),
        (44, 12),
        (48, number as u32),
        (52, load as u32),
        (56, 28),
        (patch, 896),
        (patch + 4, 0),
        (meta, count.saturating_sub(1)),
        (meta + 4, 1),
        (meta + 8, 3),
        (number, count),
        (load, 0),
        (load + 4, 256),
        (load + 8, 768),
        (load + 12, 3328),
        (load + 16, 1),
        (load + 20, 256),
        (load + 24, 512),
    ] {
        put(&mut b, offset, value);
    }
    for n in 0..count as usize {
        b[60 + n * signature_size as usize..60 + (n + 1) * signature_size as usize]
            .fill(seed.wrapping_add(n as u8));
    }
    for (i, byte) in b[data..].iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(7).wrapping_add(seed);
    }
    b
}

pub fn descriptor(version: u32, debug_count: usize) -> Vec<u8> {
    let len = match version {
        5 => 84,
        6 => 92,
        _ => 96 + debug_count * 8,
    };
    let mut b = vec![0; len];
    for (offset, value) in [
        (0, version),
        (4, 512),
        (8, 512),
        (12, 128),
        (16, 16),
        (28, 1234),
        (32, 0),
        (36, 64),
        (40, 128),
        (44, 256),
        (48, 512),
        (52, 512),
        (56, 1),
        (76, 4096),
    ] {
        put(&mut b, offset, value);
    }
    if version == 7 {
        put(&mut b, 92, debug_count as u32);
        for i in 0..debug_count {
            // TCM offsets deliberately exceed image length: these are not file offsets.
            put(&mut b, 96 + i * 8, 0x10000 + i as u32 * 256);
            put(&mut b, 100 + i * 8, 256);
        }
    }
    b
}

pub fn wrapper(descriptor: &[u8], image: &[u8]) -> Vec<u8> {
    let data = 24 + descriptor.len();
    let mut b = vec![0; data + image.len()];
    for (offset, value) in [
        (0, 0x10de),
        (4, 1),
        (8, b.len().next_multiple_of(256) as u32),
        (12, 24),
        (16, data as u32),
        (20, image.len() as u32),
    ] {
        put(&mut b, offset, value);
    }
    b[24..data].copy_from_slice(descriptor);
    b[data..].copy_from_slice(image);
    b
}
