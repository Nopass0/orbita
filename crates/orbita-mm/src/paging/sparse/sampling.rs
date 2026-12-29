//! Observe only hardware Accessed bits. Never clear a bit, change a page
//! right, trigger a shootdown or read a mapped user byte.
use super::{ADDR_MASK, FrameMemory, LEVELS, PAGE, Protection, TABLE, index, range, table};

const ACCESSED: u64 = 1 << 5;

/// One CPU-stopped primary image group, after publication with final rights.
/// The caller must own this inactive user context throughout the walk.
/// Return one Accessed bit per page, least-significant bit first, only if
/// the whole request is a private, user-readable R or RX mapping on one PT.
pub fn observed(mem: &dyn FrameMemory, root: u64, at: u64, pages: u8, rights: u32) -> Option<u16> {
    if root == 0 || root & !ADDR_MASK != 0 || !(1..=16).contains(&pages) || !matches!(rights, 1 | 5)
    {
        return None;
    }
    let len = u64::from(pages) * PAGE;
    let _ = range(at, len)?;
    let start = index(at, 12);
    let end = start + usize::from(pages);
    if end > 512 {
        return None;
    }
    let mut parent = root;
    for shift in LEVELS {
        let link = mem.frame(parent)?[index(at, shift)];
        if !table(link) || link & !(ADDR_MASK | ACCESSED) != TABLE {
            return None;
        }
        parent = link & ADDR_MASK;
    }
    let expected = Protection::isolated(u64::from(rights)).flags()?;
    let mut touched = 0;
    for (i, &v) in mem.frame(parent)?[start..end].iter().enumerate() {
        if v & ADDR_MASK == 0 || v & !(ADDR_MASK | ACCESSED) != expected {
            return None;
        }
        touched |= u16::from(v & ACCESSED != 0) << i;
    }
    Some(touched)
}
