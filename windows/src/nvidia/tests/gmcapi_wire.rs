use nv_win_core::gpu::gmcapi::{self, Error};
use nv_win_core::gpu::gsp_rpc::{gmcapi_cmd, GmcApiHeader, MSG_ELEM_HDR_620_NO_ENC};

fn write32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn request() -> Vec<u8> {
    let mut bytes = vec![0; 4096];
    let (used, pages) = gmcapi::encode(
        &mut bytes,
        GmcApiHeader::request(gmcapi_cmd::GSP_INIT, 8, 0x1234, 48 * 1024),
        &[0x35; 8],
    )
    .unwrap();
    assert_eq!((used, pages), (72, 1));
    bytes
}

#[test]
fn gsp_init_uses_gmcapi_header_directly_without_vgpu_rpc_header() {
    let bytes = request();
    assert_eq!(&bytes[12..16], &0x2610de7eu32.to_le_bytes());
    assert_eq!(&bytes[24..28], &gmcapi_cmd::GSP_INIT.to_le_bytes());
    assert_eq!(&bytes[28..32], &8u32.to_le_bytes());
    assert_eq!(&bytes[32..40], &0x1234u64.to_le_bytes());
    assert_eq!(&bytes[40..44], &(48 * 1024u32).to_le_bytes());
    assert!(bytes[44..64].iter().all(|value| *value == 0));
    let frame = gmcapi::decode(&bytes).unwrap();
    assert_eq!(frame.payload, &[0x35; 8]);
    assert!(!frame.header.is_response());
}

#[test]
fn responses_are_matched_by_command_sequence_capacity_and_remote_status() {
    let mut bytes = vec![0; 4096];
    let header = GmcApiHeader::response(gmcapi_cmd::GSP_INIT, 8, u64::MAX, 0);
    gmcapi::encode(&mut bytes, header, &[0xab; 8]).unwrap();
    let frame = gmcapi::decode(&bytes).unwrap();
    assert_eq!(
        frame.response_to(gmcapi_cmd::GSP_INIT, u64::MAX, 8),
        Ok(&[0xab; 8][..])
    );
    assert_eq!(
        frame.response_to(gmcapi_cmd::GSP_INIT, 0, 8),
        Err(Error::WrongSequence)
    );
    assert_eq!(
        frame.response_to(gmcapi_cmd::GSP_SUSPEND, u64::MAX, 8),
        Err(Error::WrongCommand)
    );
    assert_eq!(
        frame.response_to(gmcapi_cmd::GSP_INIT, u64::MAX, 7),
        Err(Error::ResponseTooLarge)
    );
    write32(&mut bytes, MSG_ELEM_HDR_620_NO_ENC + 16, 0x56);
    assert_eq!(
        gmcapi::decode(&bytes)
            .unwrap()
            .response_to(gmcapi_cmd::GSP_INIT, u64::MAX, 8),
        Err(Error::RemoteStatus(0x56))
    );
    assert_eq!(
        gmcapi::decode(&request())
            .unwrap()
            .response_to(gmcapi_cmd::GSP_INIT, 0x1234, 8),
        Err(Error::UnexpectedRequest)
    );
    let malformed = gmcapi::Frame {
        header: GmcApiHeader::response(gmcapi_cmd::GSP_INIT, 99, 1, 0),
        payload: &[],
    };
    assert_eq!(
        malformed.response_to(gmcapi_cmd::GSP_INIT, 1, 99),
        Err(Error::BadLength)
    );
}

#[test]
fn all_queue_size_fields_and_reserved_bytes_must_agree() {
    let base = request();
    for (offset, value) in [(4, 63), (4, 4097), (16, 1), (28, 9)] {
        let mut bytes = base.clone();
        write32(&mut bytes, offset, value);
        assert_eq!(gmcapi::decode(&bytes), Err(Error::BadLength));
    }
    for offset in [20, 44, 48, 52, 56, 60] {
        let mut bytes = base.clone();
        write32(&mut bytes, offset, 1);
        assert_eq!(gmcapi::decode(&bytes), Err(Error::ReservedNonzero));
    }
    for offset in [8, 12] {
        let mut bytes = base.clone();
        write32(&mut bytes, offset, 0);
        assert_eq!(gmcapi::decode(&bytes), Err(Error::BadTransport));
    }
    for command in [0, 0xffff, 0x80010001, 0x02010001] {
        let mut bytes = base.clone();
        write32(&mut bytes, 24, command);
        assert_eq!(gmcapi::decode(&bytes), Err(Error::InvalidCommand));
    }
}

#[test]
fn frame_limits_and_page_counts_cover_large_static_info_responses() {
    for length in [0, 1, 4031, 4032, 4033, 48 * 1024, gmcapi::MAX_PAYLOAD_BYTES] {
        let payload = vec![0xc3; length];
        let mut bytes = vec![0; 65536];
        let (used, pages) = gmcapi::encode(
            &mut bytes,
            GmcApiHeader::response(gmcapi_cmd::GSP_INIT, length as u32, 1, 0),
            &payload,
        )
        .unwrap();
        assert_eq!(used, 64 + length);
        assert_eq!(pages as usize, used.div_ceil(4096));
        assert_eq!(gmcapi::decode(&bytes).unwrap().payload, payload);
    }
    let mut output = vec![0xa5; 65537];
    let payload = vec![0; gmcapi::MAX_PAYLOAD_BYTES + 1];
    assert_eq!(
        gmcapi::encode(
            &mut output,
            GmcApiHeader::request(gmcapi_cmd::GSP_INIT, payload.len() as u32, 0, 0),
            &payload
        ),
        Err(Error::BadLength)
    );
    assert!(output.iter().all(|value| *value == 0xa5));
}

#[test]
fn incomplete_records_and_malformed_sweep_are_bounded() {
    let bytes = request();
    for length in 0..72 {
        assert!(gmcapi::decode(&bytes[..length]).is_err());
    }
    let mut seed = 0x62004050u32;
    for i in 0..4096 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let mut bad = bytes.clone();
        write32(&mut bad, (i % 16) * 4, seed);
        let _ = gmcapi::decode(&bad[..(seed as usize) % bad.len()]);
    }
    let mut short = vec![0xa5; 63];
    assert_eq!(
        gmcapi::encode(
            &mut short,
            GmcApiHeader::request(gmcapi_cmd::GSP_INIT, 0, 0, 0),
            &[]
        ),
        Err(Error::BufferTooSmall)
    );
    assert!(short.iter().all(|value| *value == 0xa5));
}
