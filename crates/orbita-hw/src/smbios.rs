//! Read installed system RAM from SMBIOS 2.x and 3.x. Neither the kernel
//! heap nor a sum including PCI MMIO ranges represents installed memory.
//! See DMTF DSP0134 3.8.0 §§5.2, 7.17, 7.18.
const MAX_TABLE: usize = 16 << 20;

fn checksum(data: &[u8]) -> bool {
    data.iter().copied().fold(0u8, u8::wrapping_add) == 0
}

fn word(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn dword(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Validate the entry point checksums and return the physical table start
/// and maximum readable length. The caller still validates the firmware map.
pub fn table_bounds(entry: &[u8]) -> Option<(u64, usize)> {
    let (address, len) = if entry.starts_with(b"_SM3_") {
        let bytes = *entry.get(6)? as usize;
        if bytes < 24 || !checksum(entry.get(..bytes)?) {
            return None;
        }
        (
            u64::from_le_bytes(entry[16..24].try_into().ok()?),
            dword(entry, 12)? as usize,
        )
    } else if entry.starts_with(b"_SM_") {
        let bytes = *entry.get(5)? as usize;
        if bytes < 31
            || !checksum(entry.get(..bytes)?)
            || &entry[16..21] != b"_DMI_"
            || !checksum(&entry[16..31])
        {
            return None;
        }
        (u64::from(dword(entry, 24)?), word(entry, 22)? as usize)
    } else {
        return None;
    };
    if address == 0 || !(6..=MAX_TABLE).contains(&len) {
        return None;
    }
    address.checked_add(len as u64)?;
    Some((address, len))
}

fn next<'a>(table: &mut &'a [u8]) -> Option<&'a [u8]> {
    let size = *table.get(1)? as usize;
    if size < 4 {
        return None;
    }
    let (record, strings) = table.split_at_checked(size)?;
    let end = strings.windows(2).position(|p| p == [0, 0])?;
    *table = &strings[end + 2..];
    Some(record)
}

/// Sum populated type 17 slots belonging to system-memory arrays (type 16).
/// Unknown sizes, incomplete tables and missing end markers have no total.
/// An empty socket has zero capacity and a graphics array is not system RAM.
pub fn installed_bytes(table: &[u8]) -> Option<u64> {
    let mut arrays = [0u16; 128];
    let mut count = 0;
    let mut rest = table;
    loop {
        let row = next(&mut rest)?;
        match row[0] {
            16 if *row.get(5)? == 3 => {
                *arrays.get_mut(count)? = word(row, 2)?;
                count += 1;
            }
            127 => break,
            _ => {}
        }
    }
    rest = table;
    let mut total = 0u64;
    loop {
        let row = next(&mut rest)?;
        if row[0] == 127 {
            return (total > 0).then_some(total);
        }
        if row[0] != 17 || !arrays[..count].contains(&word(row, 4)?) {
            continue;
        }
        let size = match word(row, 12)? {
            0 => continue,
            0xffff => return None,
            0x7fff => {
                let extended = dword(row, 28)?;
                if extended < 0x7fff || extended >> 31 != 0 {
                    return None;
                }
                u64::from(extended) << 20
            }
            v if v & 0x8000 != 0 => u64::from(v & 0x7fff) << 10,
            v => u64::from(v) << 20,
        };
        total = total.checked_add(size)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    #[test]
    fn both_anchors_validate_checksums_overflows_and_bounds() {
        let mut entry = [0u8; 31];
        entry[..5].copy_from_slice(b"_SM3_");
        entry[6] = 24;
        entry[12..16].copy_from_slice(&4096u32.to_le_bytes());
        entry[16..24].copy_from_slice(&0x101000000u64.to_le_bytes());
        entry[5] = 0u8.wrapping_sub(entry.into_iter().fold(0u8, u8::wrapping_add));
        assert_eq!(table_bounds(&entry), Some((0x101000000, 4096)));
        for n in 0..24 {
            assert_eq!(table_bounds(&entry[..n]), None);
        }
        entry[5] ^= 1;
        assert_eq!(table_bounds(&entry), None);
        entry[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
        entry[5] = entry[5].wrapping_sub(entry.into_iter().fold(0u8, u8::wrapping_add));
        assert_eq!(table_bounds(&entry), None);
        let mut entry = [0u8; 31];
        entry[..4].copy_from_slice(b"_SM_");
        entry[5] = 31;
        entry[16..21].copy_from_slice(b"_DMI_");
        entry[22..24].copy_from_slice(&1024u16.to_le_bytes());
        entry[24..28].copy_from_slice(&0x100000u32.to_le_bytes());
        entry[21] = 0u8.wrapping_sub(entry[16..].iter().copied().fold(0u8, u8::wrapping_add));
        entry[4] = 0u8.wrapping_sub(entry.into_iter().fold(0u8, u8::wrapping_add));
        assert_eq!(table_bounds(&entry), Some((0x100000, 1024)));
        entry[21] ^= 1;
        assert_eq!(table_bounds(&entry), None);
    }

    fn dimm(bytes: &mut Vec<u8>, parent: u8, size: u16, ext: u32) {
        let mut slot = [0u8; 34];
        slot[0] = 17;
        slot[1] = 32;
        slot[4] = parent;
        slot[12..14].copy_from_slice(&size.to_le_bytes());
        slot[28..32].copy_from_slice(&ext.to_le_bytes());
        bytes.extend_from_slice(&slot);
    }

    #[test]
    fn distinguishes_empty_slots_video_and_extended_dimm_capacity() {
        let mut table = Vec::from([16, 6, 11, 0, 0, 3, b'X', 0, 0, 16, 6, 15, 0, 0, 4, 0, 0]);
        dimm(&mut table, 11, 512, 0);
        dimm(&mut table, 11, 0, 0);
        dimm(&mut table, 11, 0x7fff, 65536);
        dimm(&mut table, 11, 0x8000 | 2048, 0);
        dimm(&mut table, 15, 4096, 0);
        table.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        assert_eq!(installed_bytes(&table), Some((65536 + 512 + 2) << 20));
        for n in 0..table.len() {
            assert_eq!(installed_bytes(&table[..n]), None);
        }
        table[1] = 2;
        assert_eq!(installed_bytes(&table), None);
    }

    #[test]
    fn unknown_capacity_does_not_return_a_partial_total() {
        let mut table = Vec::from([16, 6, 11, 0, 0, 3, 0, 0]);
        dimm(&mut table, 11, 1024, 0);
        dimm(&mut table, 11, 0xffff, 0);
        table.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        assert_eq!(installed_bytes(&table), None);
    }
}
