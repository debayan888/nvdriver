//! Plain R620 GMCAPI queue-element framing, without a legacy vGPU RPC header.
//! Sources: NVIDIA open modules f6913565, `gmcapi_base.h` and
//! `message_queue_cpu.c`. No MMIO, encryption or GPU execution is performed.

use super::gsp_rpc::{
    mctp_create_nvdm_header, mctp_create_transport_header, GmcApiHeader, GMCAPI_HEADER_BYTES,
    GMCAPI_HEADER_COMMAND_FLAGS_RESPONSE, GMCAPI_HEADER_COMMAND_ID_MASK, MCTP_MAGIC,
    MCTP_MAGIC_SEEN, MSG_ELEM_HDR_620_NO_ENC, MSG_ELEM_MAX_BYTES, MSG_PAGE_BYTES, NVDM_TYPE_GMCAPI,
};

pub const MAX_PAYLOAD_BYTES: usize =
    MSG_ELEM_MAX_BYTES - MSG_ELEM_HDR_620_NO_ENC - GMCAPI_HEADER_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BufferTooSmall,
    BadMagic,
    StaleMessage,
    BadTransport,
    BadLength,
    InvalidCommand,
    ReservedNonzero,
    UnexpectedRequest,
    WrongCommand,
    WrongSequence,
    ResponseTooLarge,
    RemoteStatus(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub header: GmcApiHeader,
    pub payload: &'a [u8],
}

fn read32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn valid_command(command: u32) -> bool {
    command & !(GMCAPI_HEADER_COMMAND_ID_MASK | GMCAPI_HEADER_COMMAND_FLAGS_RESPONSE) == 0
        && command & GMCAPI_HEADER_COMMAND_ID_MASK > 0xffff
}

/// Return (logical bytes, occupied 4 KiB queue elements). The caller's queue
/// writer must clear the last element's unused tail. Failed validation does
/// not change `output`. Encrypted/CC messages require a separate verified path.
pub fn encode(
    output: &mut [u8],
    header: GmcApiHeader,
    payload: &[u8],
) -> Result<(usize, u32), Error> {
    if !valid_command(header.command) {
        return Err(Error::InvalidCommand);
    }
    if payload.len() > MAX_PAYLOAD_BYTES || payload.len() != header.size as usize {
        return Err(Error::BadLength);
    }
    let nvdm_bytes = GMCAPI_HEADER_BYTES + payload.len();
    let total = MSG_ELEM_HDR_620_NO_ENC + nvdm_bytes;
    if output.len() < total {
        return Err(Error::BufferTooSmall);
    }
    for byte in &mut output[..MSG_ELEM_HDR_620_NO_ENC] {
        *byte = core::hint::black_box(0);
    }
    for (offset, value) in [
        (0, MCTP_MAGIC),
        (4, total as u32),
        (8, mctp_create_transport_header(1, 1, 0, 0, 0)),
        (12, mctp_create_nvdm_header(NVDM_TYPE_GMCAPI)),
        (16, nvdm_bytes as u32),
    ] {
        output[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    header
        .encode(&mut output[MSG_ELEM_HDR_620_NO_ENC..])
        .map_err(|_| Error::BufferTooSmall)?;
    for (dest, source) in output[MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES..total]
        .iter_mut()
        .zip(payload)
    {
        *dest = core::hint::black_box(*source);
    }
    Ok((total, total.div_ceil(MSG_PAGE_BYTES) as u32))
}

/// Decode one complete unencrypted queue element, tolerating queue-page
/// padding outside the logical message. Both size fields must agree exactly.
pub fn decode(bytes: &[u8]) -> Result<Frame<'_>, Error> {
    if bytes.len() < MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES {
        return Err(Error::BufferTooSmall);
    }
    match read32(bytes, 0) {
        MCTP_MAGIC => {}
        MCTP_MAGIC_SEEN => return Err(Error::StaleMessage),
        _ => return Err(Error::BadMagic),
    }
    // These queue messages are single complete MCTP packets. Fragmented or CC
    // variants must not be silently parsed as this plaintext format.
    if read32(bytes, 8) != mctp_create_transport_header(1, 1, 0, 0, 0)
        || read32(bytes, 12) != mctp_create_nvdm_header(NVDM_TYPE_GMCAPI)
    {
        return Err(Error::BadTransport);
    }
    let total = read32(bytes, 4) as usize;
    let nvdm_bytes = read32(bytes, 16) as usize;
    if !(MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES..=MSG_ELEM_MAX_BYTES).contains(&total)
        || total > bytes.len()
        || nvdm_bytes != total - MSG_ELEM_HDR_620_NO_ENC
    {
        return Err(Error::BadLength);
    }
    if read32(bytes, 20) != 0
        || bytes[MSG_ELEM_HDR_620_NO_ENC + 20..MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES]
            .iter()
            .any(|value| *value != 0)
    {
        return Err(Error::ReservedNonzero);
    }
    let header = GmcApiHeader::decode(&bytes[MSG_ELEM_HDR_620_NO_ENC..total])
        .map_err(|_| Error::BufferTooSmall)?;
    if !valid_command(header.command) {
        return Err(Error::InvalidCommand);
    }
    if header.size as usize != nvdm_bytes - GMCAPI_HEADER_BYTES {
        return Err(Error::BadLength);
    }
    Ok(Frame {
        header,
        payload: &bytes[MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES..total],
    })
}

impl<'a> Frame<'a> {
    /// Validate a synchronous reply against its outstanding request. A response
    /// must not establish boot readiness until command, sequence, status and
    /// response capacity have all been checked.
    pub fn response_to(
        self,
        command: u32,
        sequence: u64,
        max_response_bytes: usize,
    ) -> Result<&'a [u8], Error> {
        // Frame fields are public for caller inspection; preserve the same
        // invariants even if a caller constructs a Frame without decode().
        if !valid_command(self.header.command) {
            return Err(Error::InvalidCommand);
        }
        if self.header.size as usize != self.payload.len() {
            return Err(Error::BadLength);
        }
        if !self.header.is_response() {
            return Err(Error::UnexpectedRequest);
        }
        if self.header.command_id() != command {
            return Err(Error::WrongCommand);
        }
        if self.header.sequence != sequence {
            return Err(Error::WrongSequence);
        }
        if self.payload.len() > max_response_bytes {
            return Err(Error::ResponseTooLarge);
        }
        if self.header.param != 0 {
            return Err(Error::RemoteStatus(self.header.param));
        }
        Ok(self.payload)
    }
}
