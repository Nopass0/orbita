//! Inert synthetic reply matching the measured five-load private tool.
use alloc::vec::Vec;

pub(crate) const FILE: usize = 9_678_384;
pub(crate) const USED: usize = 64 + 13 * 56;
pub(crate) const MASK: u64 = (1 << 29) | 15;
pub(crate) const READS: &[(usize, usize)] = &[
    (9_646_800, 512),
    (9_675_720, 28),
    (5060, 8),
    (4520, 512),
    (9252, 294),
];

pub(crate) fn reply() -> Vec<u8> {
    let mut bytes = Vec::from(*b"ORBRNG\x01\x01");
    for word in [
        0x268ba0u32, 13, 5, 6,
        0, 0, 0x267b60, 0x267b60, 4,
        0x268b80, 0x267b80, 0x67a630, 0x67a630, 5,
        0x8e41b0, 0x8e21b0, 0x51e80, 0x52e50, 6,
        0x937030, 0x934030, 0x4f70, 0x7164, 6,
        0x93f000, 0x939000, 5128, 5128, 6,
    ] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&MASK.to_le_bytes());
    bytes
}
