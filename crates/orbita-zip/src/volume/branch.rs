//! Reversible prefilter for the build-time package volume. Calls to the
//! same function have different displacements but the same target. Adding
//! the block-local instruction offset makes more bytes repeat for DEFLATE.
//! Input can be arbitrary data, including bytes that resemble instructions.

const MASK: u32 = (1 << 25) - 1;

/// Visit five-byte x86 direct call and jump candidates. Both passes skip
/// *all* four operand bytes, including for a candidate left unchanged.
/// Otherwise a later rewrite could alter an earlier eligibility decision.
/// Only signed 25-bit offsets qualify. Modular addition and sign extension
/// keep this set closed, so the inverse needs no instruction boundaries.
pub(super) fn convert(block: &mut [u8], encode: bool) -> usize {
    let mut at = 0;
    let mut n = 0;
    while at + 5 <= block.len() {
        if !matches!(block[at], 0xe8 | 0xe9) {
            at += 1;
            continue;
        }
        let next = at + 5;
        if matches!(block[at + 4], 0 | 255) {
            let bytes = &mut block[at + 1..next];
            let value = u32::from_le_bytes(bytes[..].try_into().unwrap());
            let position = next as u32;
            let target = if encode {
                value.wrapping_add(position)
            } else {
                value.wrapping_sub(position)
            } & MASK;
            let signed = if target >= 1 << 24 {
                target | !MASK
            } else {
                target
            };
            bytes.copy_from_slice(&signed.to_le_bytes());
            n += 1;
        }
        at = next;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn same_function_uses_same_displacement_bytes_from_both_directions() {
        let mut data = Vec::new();
        for n in 1..=8000i32 {
            data.push(if n % 2 == 0 { 0xe8 } else { 0xe9 });
            data.extend_from_slice(&(17001 - 5 * n).to_le_bytes());
        }
        let original = data.clone();
        assert_eq!(convert(&mut data, true), 8000);
        for instruction in data.chunks_exact(5) {
            assert_eq!(instruction[1..], 17001i32.to_le_bytes());
        }
        assert_eq!(convert(&mut data, false), 8000);
        assert_eq!(data, original);
    }

    #[test]
    fn coincidental_opcodes_overlaps_wraparound_and_partial_tails_are_reversible() {
        let mut data = Vec::new();
        for last in 0..=255 {
            data.extend_from_slice(&[0xe9, 0xe8, 0xff, 0xe8, last, 0, 0, 0]);
            data.extend_from_slice(&[0xe8, last, 0xff, 0xff, 0]);
            data.extend_from_slice(&[0xe8, last, 0, 0, 255]);
        }
        let mut state = 0x12345678u32;
        for _ in 0..250000 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            data.push((state >> 24) as u8);
        }
        data.extend_from_slice(&[0xe9; 8]);
        for len in (0..100).chain(data.len() - 12..=data.len()) {
            let mut encoded = data[..len].to_vec();
            let n = convert(&mut encoded, true);
            assert_eq!(convert(&mut encoded, false), n);
            assert_eq!(encoded, data[..len]);
        }
    }
}
