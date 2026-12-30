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
    bytes[84] = store(times, &mut bytes[88..112]);
    let sum = crc32(&bytes[..CHECK]);
    bytes[CHECK..].copy_from_slice(&sum.to_le_bytes());
}

pub(super) fn decode(bytes: &[u8]) -> Option<FileTimes> {
    if bytes.len() != INODE_SIZE
        || bytes[12] == 0xff
        || bytes[76..84] != *TAG
        || bytes[..4] != 1u32.to_le_bytes()
        || bytes[68..72] != INODE_KIND_FILE.to_le_bytes()
        || bytes[85..88]
            .iter()
            .chain(&bytes[112..CHECK])
            .any(|&b| b != 0)
        || bytes[CHECK..] != crc32(&bytes[..CHECK]).to_le_bytes()
    {
        return None;
    }
    load(bytes[84], &bytes[88..112])
}

// An ORBMODE1 record cannot use the tail. For a short, NUL-terminated
// component only, an older reader ignores the remaining bytes after
// the terminator but verifies them as part of the original mode CRC.
// The public name in memory never contains that padding.
pub(super) const MODE_LIMIT: usize = 27;
const OFFSET: usize = 12 + MODE_LIMIT + 1;
const MARK: &[u8; 3] = b"OT1";

pub(super) fn encode_with_mode(inode: &Inode, bytes: &mut [u8; INODE_SIZE]) {
    if inode.home_times == FileTimes::default() || inode.name[MODE_LIMIT..].iter().any(|&x| x != 0)
    {
        return;
    }
    bytes[OFFSET..OFFSET + 3].copy_from_slice(MARK);
    bytes[OFFSET + 3] = store(inode.home_times, &mut bytes[OFFSET + 4..68]);
}

// Damage to the timestamp payload also invalidates the old mode CRC.
// Do not restore the ordinary 0644 default for a damaged private record.
pub(super) fn suspect_mode(bytes: &[u8]) -> bool {
    let tag = bytes[OFFSET..OFFSET + 3] == *MARK;
    let mode = bytes[76..84] == *b"ORBMODE1";
    let short = bytes[12..OFFSET].contains(&0);
    bytes[..4] == 1u32.to_le_bytes()
        && bytes[12] != 0xff
        && bytes[68..72] == INODE_KIND_FILE.to_le_bytes()
        // If the NUL after a 27-byte name was lost the two tags still
        // identify the record. Either tag alone can itself be damaged.
        && ((tag && (mode || short))
            || (short && mode && bytes[OFFSET..68].iter().any(|&x| x != 0)))
}

pub(super) fn decode_with_mode(bytes: &[u8], name: &mut [u8; 56]) -> Option<FileTimes> {
    // Called only after the ORBMODE1 mode, CRC and reserved tail passed.
    let end = name.iter().position(|&b| b == 0)?;
    if end == 0
        || end > MODE_LIMIT
        || name[end..=MODE_LIMIT].iter().any(|&x| x != 0)
        || bytes[OFFSET..OFFSET + 3] != *MARK
    {
        return None;
    }
    name[MODE_LIMIT + 1..].fill(0);
    load(bytes[OFFSET + 3], &bytes[OFFSET + 4..68])
}

fn store(times: FileTimes, data: &mut [u8]) -> u8 {
    data[..8].copy_from_slice(&times.accessed_ns.unwrap_or(0).to_le_bytes());
    data[8..16].copy_from_slice(&times.modified_ns.unwrap_or(0).to_le_bytes());
    data[16..].copy_from_slice(&times.changed_ns.to_le_bytes());
    u8::from(times.accessed_ns.is_some()) * ACCESS | u8::from(times.modified_ns.is_some()) * MODIFY
}

fn load(mask: u8, data: &[u8]) -> Option<FileTimes> {
    if mask & !(ACCESS | MODIFY) != 0 {
        return None;
    }
    let access = i64::from_le_bytes(data[..8].try_into().ok()?);
    let modify = i64::from_le_bytes(data[8..16].try_into().ok()?);
    if (mask & ACCESS == 0 && access != 0) || (mask & MODIFY == 0 && modify != 0) {
        return None;
    }
    Some(FileTimes {
        accessed_ns: (mask & ACCESS != 0).then_some(access),
        modified_ns: (mask & MODIFY != 0).then_some(modify),
        changed_ns: i64::from_le_bytes(data[16..].try_into().ok()?),
    })
}
