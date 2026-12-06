//! Read-only decoding of the single-memory-resource form of UEFI PCI I/O
//! GetBarAttributes (UEFI 2.10 §14.4.18). No PCI or MMIO access is performed.

use super::PciAddress;

/// Validate numeric PCI I/O GetLocation fields for the segment-zero diagnostic.
///
/// Accept an 8-bit bus, a 5-bit device and a 3-bit function. Return a
/// `PciAddress` only when all four fields are representable by the
/// current PCI inventory and no narrowing can alias another function.
///
/// ```
/// use orbita_hw::bar_resource::legacy_address;
/// assert_eq!(legacy_address(0, 0, 7, 0).unwrap().device, 7);
/// assert!(legacy_address(1, 0, 7, 0).is_none());
/// ```
pub const fn legacy_address(segment: usize, bus: usize, device: usize, function: usize) -> Option<PciAddress> {
    if segment != 0 || bus > 255 || device > 31 || function > 7 {
        return None;
    }
    Some(PciAddress { segment: 0, bus: bus as u8, device: device as u8, function: function as u8 })
}

/// Header for one fixed-size UEFI QWORD address-space descriptor.
pub const QWORD_HEADER: [u8; 3] = [0x8a, 0x2b, 0x00];
/// A QWORD descriptor followed by one two-byte End Tag.
pub const SINGLE_RESOURCE_BYTES: usize = 48;

/// Check four conventional PCI configuration dwords read from offset zero.
///
/// Only an exact QEMU xHCI identity/class with a Type 0 endpoint header is
/// permitted in the diagnostic. Revision and the multifunction flag do
/// not affect eligibility. This does not access PCI or enable memory.
///
/// ```
/// use orbita_hw::bar_resource::is_qemu_xhci_endpoint;
/// assert!(is_qemu_xhci_endpoint([0x000d_1b36, 2, 0x0c03_3001, 0x0080_0000]));
/// assert!(!is_qemu_xhci_endpoint([0x000d_1b36, 2, 0x0c03_3001, 0x0001_0000]));
/// ```
pub const fn is_qemu_xhci_endpoint(config: [u32; 4]) -> bool {
    let [id, _, class_revision, layout] = config;
    id == 0x000d_1b36 && class_revision >> 8 == 0x0c0330 && ((layout >> 16) & 0x7f) == 0
}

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

    #[test]
    fn firmware_location_never_narrows_an_unrepresentable_address() {
        assert_eq!(legacy_address(0, 255, 31, 7), Some(PciAddress { segment: 0, bus: 255, device: 31, function: 7 }));
        for (s, b, d, f) in [(1, 0, 0, 0), (0, 256, 0, 0), (0, 0, 32, 0), (0, 0, 0, 8), (0, usize::MAX, 0, 0)] {
            assert_eq!(legacy_address(s, b, d, f), None);
        }
    }

    #[test]
    fn admits_only_qemu_xhci_type_zero_endpoints() {
        let ok = [0x000d_1b36, 0xabcd_0002, 0x0c03_30ff, 0xaa80_ffff];
        assert!(is_qemu_xhci_endpoint(ok));
        for (index, value) in [
            (0, 0x0194_1033), // NEC xHCI
            (0, u32::MAX),  // absent function
            (2, 0x0c03_2001), // EHCI
            (2, 0x0c02_3001), // wrong subclass
            (3, 0x0081_0000), // multifunction PCI bridge
            (3, 0x0002_0000), // CardBus bridge
        ] {
            let mut config = ok;
            config[index] = value;
            assert!(!is_qemu_xhci_endpoint(config));
        }
    }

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
