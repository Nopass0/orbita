//! DWORD results shared by live files and explicitly selected documents.
use super::Memory;
const ADDRESS: u32 = 998;
const INVALID_PARAMETER: u32 = 87;
const NEGATIVE_SEEK: u32 = 131;

pub(super) fn split(mem: &mut Memory, high: u64, value: u64, last: &mut u32) -> Result<u64, u32> {
    if high != 0 {
        mem.store(high, 4, value >> 32).map_err(|_| ADDRESS)?;
    }
    let low = value as u32;
    // A successful return may have the same bits as INVALID_FILE_SIZE
    // or INVALID_SET_FILE_POINTER. Clear any stale error in that case.
    if low == u32::MAX {
        *last = 0;
    }
    Ok(u64::from(low))
}

pub(super) fn seek(
    mem: &mut Memory,
    [_, low, high, origin]: [u64; 4],
    position: &mut u64,
    last: &mut u32,
    length: impl FnOnce() -> Result<u64, u32>,
) -> Result<u64, u32> {
    let base = match origin as u32 {
        0 => 0,
        1 => *position,
        2 => length()?,
        _ => return Err(INVALID_PARAMETER),
    };
    // With no high word the low DWORD is a signed LONG. With both
    // words present only the high one supplies the sign.
    let delta = if high == 0 {
        i64::from(low as i32)
    } else {
        let upper = mem.number(high, 4).map_err(|_| ADDRESS)?;
        ((upper << 32) | u64::from(low as u32)) as i64
    };
    let next = base.checked_add_signed(delta).ok_or(NEGATIVE_SEEK)?;
    if next > i64::MAX as u64 || (high == 0 && next > u64::from(u32::MAX)) {
        return Err(INVALID_PARAMETER);
    }
    // A rejected output pointer must not change the cursor. A seek
    // past EOF does not request storage, even for a multi-GiB offset.
    let result = split(mem, high, next, last)?;
    *position = next;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_BASE};

    #[test]
    fn a_large_size_needs_only_one_dword_of_guest_output() {
        let pe = include_bytes!("../../tests/examples/hello.exe");
        let mut mem = Memory::new(&Plan::read(pe).unwrap()).unwrap();
        let mut error = 6;
        mem.write(STACK_BASE, &[0x9a; 8]).unwrap();
        let n = (11u64 << 32) | u64::from(u32::MAX);
        assert_eq!(
            split(&mut mem, STACK_BASE, n, &mut error),
            Ok(u64::from(u32::MAX))
        );
        assert_eq!(error, 0);
        assert_eq!(mem.number(STACK_BASE, 4), Ok(11));
        assert_eq!(mem.number(STACK_BASE + 4, 4), Ok(0x9a9a_9a9a));
        assert_eq!(split(&mut mem, 0, n + 2, &mut error), Ok(1));
    }
}
