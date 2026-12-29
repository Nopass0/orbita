//! Optional dates in the 52 free bytes of an ordinary short-name inode.
//! ORBMODE1 requires a zero tail on old readers. Always leave that record
//! intact for non-default permissions. Neither record owns long names.

use super::{INODE_KIND_FILE, INODE_SIZE, Inode};
use crate::{FileTimes, portable::crc32};

const TAG: &[u8; 8] = b"ORBTIME1";
const ACCESS: u8 = 1;
const MODIFY: u8 = 2;
const CHECK: usize = 124;

pub(super) fn encode(inode: &Inode, bytes: &mut [u8; INODE_SIZE]) {
    let times = inode.home_times;
    if inode.valid != 1
        || inode.kind != INODE_KIND_FILE
        || inode.home_mode.is_some()
        || inode.name[0] == 0xff
        || times == FileTimes::default()
    {
        return;
    }
    bytes[76..84].copy_from_slice(TAG);
    bytes[84] = u8::from(times.accessed_ns.is_some()) * ACCESS
        | u8::from(times.modified_ns.is_some()) * MODIFY;
    // Each field can use the entire signed range, including zero.
    bytes[88..96].copy_from_slice(&times.accessed_ns.unwrap_or(0).to_le_bytes());
    bytes[96..104].copy_from_slice(&times.modified_ns.unwrap_or(0).to_le_bytes());
    bytes[104..112].copy_from_slice(&times.changed_ns.to_le_bytes());
    let sum = crc32(&bytes[..CHECK]);
    bytes[CHECK..].copy_from_slice(&sum.to_le_bytes());
}

pub(super) fn decode(bytes: &[u8]) -> Option<FileTimes> {
    if bytes.len() != INODE_SIZE
        || bytes[12] == 0xff
        || bytes[76..84] != *TAG
        || bytes[..4] != 1u32.to_le_bytes()
        || bytes[68..72] != INODE_KIND_FILE.to_le_bytes()
        || bytes[84] & !(ACCESS | MODIFY) != 0
        || bytes[85..88]
            .iter()
            .chain(&bytes[112..CHECK])
            .any(|&b| b != 0)
        || bytes[CHECK..] != crc32(&bytes[..CHECK]).to_le_bytes()
    {
        return None;
    }
    let access = i64::from_le_bytes(bytes[88..96].try_into().ok()?);
    let modify = i64::from_le_bytes(bytes[96..104].try_into().ok()?);
    if (bytes[84] & ACCESS == 0 && access != 0) || (bytes[84] & MODIFY == 0 && modify != 0) {
        return None;
    }
    Some(FileTimes {
        accessed_ns: (bytes[84] & ACCESS != 0).then_some(access),
        modified_ns: (bytes[84] & MODIFY != 0).then_some(modify),
        changed_ns: i64::from_le_bytes(bytes[104..112].try_into().ok()?),
    })
}
