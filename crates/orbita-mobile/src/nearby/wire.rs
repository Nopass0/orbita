//! Orbita Nearby v1. The broker alone generates STATUS, and relays all
//! other complete records unchanged. There are no native-endian fields.
use super::Mode;
use alloc::vec::Vec;

const MAGIC: &[u8; 4] = b"ONR1";
pub const HEADER: usize = 16;
pub const MAX_FRAME: usize = 4096;
pub const CHUNK: usize = MAX_FRAME - HEADER - 4;
pub const STATUS: u8 = 0;
pub const QUERY: u8 = 1;
pub const HELLO: u8 = 2;
pub const OFFER: u8 = 3;
pub const ACCEPT: u8 = 4;
pub const DATA: u8 = 5;
pub const ACK: u8 = 6;
pub const SAVED: u8 = 7;
pub const REJECT: u8 = 8;
pub const CANCEL: u8 = 9;
pub const ERROR: u8 = 10;
pub const BYE: u8 = 11;

pub struct Packet<'a> {
    pub kind: u8,
    pub mode: u8,
    pub epoch: u32,
    pub id: u32,
    pub body: &'a [u8],
}

pub fn u32_at(bytes: &[u8], index: usize) -> u32 {
    u32::from_le_bytes([
        bytes[index],
        bytes[index + 1],
        bytes[index + 2],
        bytes[index + 3],
    ])
}

/// Pump one complete record from an arbitrary fragment of a console stream.
/// Untrusted lengths never cause a reservation beyond one frame.
pub fn take<'a>(buffer: &'a mut Vec<u8>, input: &mut &[u8]) -> Result<Option<Packet<'a>>, ()> {
    fn append(buffer: &mut Vec<u8>, bytes: &mut &[u8], desired: usize) -> bool {
        let n = (desired - buffer.len()).min(bytes.len());
        let (part, remaining) = bytes.split_at(n);
        buffer.extend_from_slice(part);
        *bytes = remaining;
        buffer.len() == desired
    }
    if buffer.len() < HEADER && !append(buffer, input, HEADER) {
        return Ok(None);
    }
    let size = HEADER + u16::from_le_bytes([buffer[6], buffer[7]]) as usize;
    if &buffer[..4] != MAGIC || size > MAX_FRAME || size < buffer.len() {
        return Err(());
    }
    if !append(buffer, input, size) {
        return Ok(None);
    }
    Ok(Some(Packet {
        kind: buffer[4],
        mode: buffer[5],
        epoch: u32_at(buffer, 8),
        id: u32_at(buffer, 12),
        body: &buffer[HEADER..],
    }))
}

/// Reuse the outgoing allocation for successive data packets.
pub fn encode(
    out: &mut Vec<u8>,
    kind: u8,
    mode: Option<Mode>,
    epoch: u32,
    id: u32,
    prefix: &[u8],
    data: &[u8],
) {
    let size = prefix.len() + data.len();
    debug_assert!(size + HEADER <= MAX_FRAME);
    out.clear();
    out.extend_from_slice(MAGIC);
    out.push(kind);
    out.push(mode.map_or(0, |mode| mode as u8));
    out.extend_from_slice(&(size as u16).to_le_bytes());
    out.extend_from_slice(&epoch.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(prefix);
    out.extend_from_slice(data);
}
