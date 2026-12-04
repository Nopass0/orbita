//! Read-only decoding of the single-memory-resource form of UEFI PCI I/O
//! GetBarAttributes (UEFI 2.10 §14.4.18). No PCI or MMIO access is performed.

/// Header for one fixed-size UEFI QWORD address-space descriptor.
pub const QWORD_HEADER: [u8; 3] = [0x8a, 0x2b, 0x00];
/// A QWORD descriptor followed by one two-byte End Tag.
pub const SINGLE_RESOURCE_BYTES: usize = 48;

/// Return the number of bytes in a single assigned memory BAR. Reject
/// unsupported descriptor forms, non-memory resources, invalid checksums,
/// unassigned addresses and overflow. Never infer a length from a PCI mask.
///
/// Example: a truncated buffer returns `None`.
pub fn assigned_memory_length(bytes: &[u8]) -> Option<usize> {
    let bytes: &[u8; SINGLE_RESOURCE_BYTES] = bytes.try_into().ok()?;
    if bytes[..3] != QWORD_HEADER || bytes[3] != 0 || bytes[46] != 0x79
        || (bytes[47] != 0 && bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0)
    {
        return None;
    }
    let base = u64::from_le_bytes(bytes[14..22].try_into().ok()?);
    let len = u64::from_le_bytes(bytes[38..46].try_into().ok()?);
    if base == 0 || len == 0 || base.checked_add(len - 1).is_none() {
        return None;
    }
    usize::try_from(len).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem(base: u64, len: u64) -> [u8; SINGLE_RESOURCE_BYTES] {
        let mut bytes = [0; SINGLE_RESOURCE_BYTES];
        bytes[..3].copy_from_slice(&QWORD_HEADER);
        bytes[14..22].copy_from_slice(&base.to_le_bytes());
        bytes[38..46].copy_from_slice(&len.to_le_bytes());
        bytes[46] = 0x79;
        bytes
    }

    #[test]
    fn accepts_an_assigned_bar_and_preserves_64_bit_base() {
        let bytes = mem(0x80_fe00_0000, 16 * 1024);
        assert_eq!(assigned_memory_length(&bytes), Some(16384));
    }

    #[test]
    fn rejects_missing_or_ambiguous_descriptors_and_bad_checksums() {
        let mut bytes = mem(0xe000_0000, 4096);
        assert_eq!(assigned_memory_length(&bytes[..47]), None);
        bytes[46] = 0x8a;
        assert_eq!(assigned_memory_length(&bytes), None);
        bytes[46] = 0x79;
        let sum = bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        bytes[47] = 0u8.wrapping_sub(sum);
        assert_ne!(bytes[47], 0);
        assert_eq!(assigned_memory_length(&bytes), Some(4096));
        bytes[47] = bytes[47].wrapping_add(1);
        assert_eq!(assigned_memory_length(&bytes), None);
    }

    #[test]
    fn rejects_io_unassigned_and_wrapping_ranges() {
        assert_eq!(assigned_memory_length(&mem(u64::MAX - 1, 4)), None);
        assert_eq!(assigned_memory_length(&mem(0, 4096)), None);
        assert_eq!(assigned_memory_length(&mem(0xe000_0000, 0)), None);
        let mut io = mem(0xc000, 256);
        io[3] = 1;
        assert_eq!(assigned_memory_length(&io), None);
    }
}
