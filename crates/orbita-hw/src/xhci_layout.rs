//! Read-only decoding of a copied xHCI capability register prefix.
//!
//! This module never maps MMIO, probes BAR sizes, or takes controller ownership.
//! See the xHCI 1.2b requirements specification, §§5.3–5.6.

use core::ops::Range;

/// Fixed prefix through RTSOFF, inclusive. HCCPARAMS2 is not consumed.
pub const XHCI_CAP_PREFIX_LEN: usize = 0x1c;

/// Validated byte ranges within a caller-supplied BAR aperture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XhciLayout {
    /// BCD controller interface version from HCIVERSION.
    pub version: u16,
    /// Maximum device slots, excluding management doorbell zero.
    pub slots: u8,
    /// Number of interrupter register sets.
    pub interrupters: u16,
    /// Number of root-hub port register sets.
    pub ports: u8,
    /// Operational registers through the last advertised port.
    pub operational: Range<usize>,
    /// Runtime registers through the last advertised interrupter.
    pub runtime: Range<usize>,
    /// Doorbells including the host-controller command doorbell.
    pub doorbells: Range<usize>,
}

/// Why the supplied bytes cannot describe a usable xHCI layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XhciLayoutError {
    /// The prefix or declared accessible aperture is too short.
    Truncated,
    /// The header does not describe supported xHCI 1.x geometry.
    Header,
    /// A register block extends beyond the aperture.
    OutsideAperture,
    /// Register blocks overlap the capability registers or each other.
    Overlap,
}

fn range(start: usize, len: usize, aperture: usize) -> Result<Range<usize>, XhciLayoutError> {
    match start.checked_add(len) {
        Some(end) if end <= aperture => Ok(start..end),
        _ => Err(XhciLayoutError::OutsideAperture),
    }
}

/// Interpret a fixed little-endian capability prefix and its accessible BAR size.
///
/// The input is a copy of the prefix (not an MMIO reference); `aperture_len`
/// is the actual length the caller can access, not a size from the registers.
/// Returns byte ranges for later use, without accessing any of those ranges.
/// Unknown later interfaces are not automatically treated as xHCI 1.x.
///
/// ```
/// use orbita_hw::xhci_layout::{decode, XhciLayoutError, XHCI_CAP_PREFIX_LEN};
/// let zero = [0; XHCI_CAP_PREFIX_LEN];
/// assert_eq!(decode(&zero, 0x4000), Err(XhciLayoutError::Header));
/// ```
pub fn decode(prefix: &[u8], aperture_len: usize) -> Result<XhciLayout, XhciLayoutError> {
    use XhciLayoutError::{Header, Overlap, Truncated};

    let Some(prefix) = prefix.first_chunk::<XHCI_CAP_PREFIX_LEN>() else {
        return Err(Truncated);
    };
    if aperture_len < XHCI_CAP_PREFIX_LEN {
        return Err(Truncated);
    }
    let dword = |from: usize| {
        u32::from_le_bytes([
            prefix[from], prefix[from + 1], prefix[from + 2], prefix[from + 3],
        ])
    };
    let cap_len = usize::from(prefix[0]);
    let version = u16::from_le_bytes([prefix[2], prefix[3]]);
    let structure = dword(4);
    let slots = structure as u8;
    let interrupters = ((structure >> 8) & 0x07ff) as u16;
    let ports = (structure >> 24) as u8;
    if cap_len < XHCI_CAP_PREFIX_LEN
        || cap_len & 3 != 0
        || version >> 8 != 1
        || slots == 0
        || interrupters == 0
        || ports == 0
    {
        return Err(Header);
    }

    let operational = range(cap_len, 0x400 + usize::from(ports) * 0x10, aperture_len)?;
    let runtime = range(
        (dword(0x18) & !0x1f) as usize,
        0x20 + usize::from(interrupters) * 0x20,
        aperture_len,
    )?;
    let doorbells = range(
        (dword(0x14) & !3) as usize,
        (1 + usize::from(slots)) * 4,
        aperture_len,
    )?;
    let overlap = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    if runtime.start < cap_len || doorbells.start < cap_len
        || overlap(&operational, &runtime)
        || overlap(&operational, &doorbells)
        || overlap(&runtime, &doorbells)
    {
        return Err(Overlap);
    }

    Ok(XhciLayout { version, slots, interrupters, ports, operational, runtime, doorbells })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> [u8; XHCI_CAP_PREFIX_LEN] {
        let mut cap = [0; XHCI_CAP_PREFIX_LEN];
        cap[0] = 0x40;
        cap[2..4].copy_from_slice(&0x0110u16.to_le_bytes());
        cap[4..8].copy_from_slice(&0x0800_1040u32.to_le_bytes());
        cap[0x14..0x18].copy_from_slice(&0x2003u32.to_le_bytes());
        cap[0x18..0x1c].copy_from_slice(&0x101fu32.to_le_bytes());
        cap
    }

    #[test]
    fn reads_little_endian_ranges_and_masks_reserved_offset_bits() {
        assert_eq!(decode(&fixture(), 0x2104), Ok(XhciLayout {
            version: 0x0110,
            slots: 64,
            interrupters: 16,
            ports: 8,
            operational: 0x40..0x4c0,
            runtime: 0x1000..0x1220,
            doorbells: 0x2000..0x2104,
        }));
    }

    #[test]
    fn accepts_read_only_qemu_xhci_snapshot() {
        // Q35, QEMU qemu-xhci (1b36:000d), OVMF assigned a 16 KiB BAR0.
        let words = [
            0x0100_0040u32, 0x0800_1040, 0x0000_000f, 0,
            0x0008_7001, 0x0000_2000, 0x0000_1000,
        ];
        let mut cap = [0; XHCI_CAP_PREFIX_LEN];
        for (output, word) in cap.chunks_exact_mut(4).zip(words) {
            output.copy_from_slice(&word.to_le_bytes());
        }
        let geometry = decode(&cap, 0x4000).unwrap();
        assert_eq!(geometry.version, 0x0100);
        assert_eq!((geometry.slots, geometry.interrupters, geometry.ports), (64, 16, 8));
        assert_eq!(geometry.operational, 0x40..0x4c0);
        assert_eq!(geometry.runtime, 0x1000..0x1220);
        assert_eq!(geometry.doorbells, 0x2000..0x2104);
    }

    #[test]
    fn checks_the_entire_aperture_including_the_last_doorbell() {
        let mut cap = fixture();
        assert_eq!(decode(&cap[..0x1b], 0x4000), Err(XhciLayoutError::Truncated));
        assert_eq!(decode(&cap, 0x1b), Err(XhciLayoutError::Truncated));
        assert_eq!(decode(&cap, 0x2103), Err(XhciLayoutError::OutsideAperture));
        cap[0x14..0x18].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&cap, 0x4000), Err(XhciLayoutError::OutsideAperture));
    }

    #[test]
    fn rejects_aliasing_and_unsupported_headers() {
        let mut cap = fixture();
        cap[0x14..0x18].copy_from_slice(&0x1100u32.to_le_bytes());
        assert_eq!(decode(&cap, 0x4000), Err(XhciLayoutError::Overlap));
        cap[0] = 0x1a;
        assert_eq!(decode(&cap, 0x4000), Err(XhciLayoutError::Header));
        assert_eq!(decode(&[255; XHCI_CAP_PREFIX_LEN], 0x4000), Err(XhciLayoutError::Header));
    }
}
