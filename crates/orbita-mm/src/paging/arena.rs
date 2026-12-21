//! Grow a user arena without changing the identity map or the ELF/stack ABI.
//! Frames are appended in page-table preorder. Reserve the entire increment
//! before publishing any entry, so a short physical allocation is reversible.
use super::{ADDR_MASK, ENTRIES, FrameMemory, PAGE_SIZE, PRESENT, USER, WRITABLE};

/// Dedicated lower-canonical 512 GiB window, outside the low identity map.
pub const SLOT: usize = 64;
/// First user byte of the dynamic heap.
pub const BASE: u64 = (SLOT as u64) << 39;
const FLAGS: u64 = PRESENT | USER | WRITABLE;
const PD: usize = ENTRIES * ENTRIES;
const CAPACITY: usize = PD * ENTRIES;

/// Total number of backing pages including all intermediate tables.
pub fn footprint(pages: usize) -> Option<usize> {
    (pages <= CAPACITY)
        .then(|| pages + pages.div_ceil(ENTRIES) + pages.div_ceil(PD) + usize::from(pages != 0))
}

/// Number of committed data pages needed for a non-empty extension.
pub fn extend(pages: usize, bytes: u64) -> Option<usize> {
    if bytes == 0 {
        return None;
    }
    let count = usize::try_from(bytes.div_ceil(PAGE_SIZE as u64)).ok()?;
    pages.checked_add(count).filter(|p| *p <= CAPACITY)
}

/// Physical frame holding an arena data page, skipping the table pages.
pub fn data(frames: &[u64], page: usize) -> Option<u64> {
    frames.get(footprint(page.checked_add(1)?)? - 1).copied()
}

/// Link a previously allocated suffix. Every frame must be private, zeroed
/// on allocation, identity accessible, and remain owned by this root.
pub fn publish(
    mem: &mut dyn FrameMemory,
    root: u64,
    old: usize,
    new: usize,
    frames: &[u64],
) -> Option<u64> {
    if new <= old || footprint(new)? != frames.len() {
        return None;
    }
    let entry = mem.frame(root)?[SLOT];
    if (old == 0 && entry != 0) || (old != 0 && entry & ADDR_MASK != frames[0]) {
        return None;
    }
    for &f in &frames[footprint(old)?..] {
        if f == 0 || f & !ADDR_MASK != 0 || mem.frame(f).is_none() {
            return None;
        }
    }
    let pdpt = frames[0];
    for page in old..new {
        let table = page / PD;
        let dir = page / ENTRIES;
        let pd = frames[1 + table * (PD + ENTRIES + 1)];
        let pt = frames[2 + dir * (ENTRIES + 1) + table];
        if page % PD == 0 {
            mem.frame_mut(pdpt)?[table] = pd | FLAGS;
        }
        if page % ENTRIES == 0 {
            mem.frame_mut(pd)?[dir % ENTRIES] = pt | FLAGS;
        }
        mem.frame_mut(pt)?[page % ENTRIES] = data(frames, page)? | FLAGS;
    }
    mem.frame_mut(root)?[SLOT] = pdpt | FLAGS;
    Some(BASE + (old * PAGE_SIZE) as u64)
}

/// Validate every referenced user leaf in the active address space.
pub fn contains(mem: &dyn FrameMemory, root: u64, ptr: u64, length: u64) -> bool {
    let Some(end) = ptr.checked_add(length.max(1)) else {
        return false;
    };
    if ptr < BASE || end > BASE + (1 << 39) {
        return false;
    }
    let mut cursor = ptr & !0xfff;
    while cursor < end {
        let mut frame = root;
        for shift in [39, 30, 21, 12] {
            let Some(table) = mem.frame(frame) else {
                return false;
            };
            let entry = table[((cursor >> shift) & 511) as usize];
            if entry & FLAGS != FLAGS || entry & super::HUGE != 0 {
                return false;
            }
            frame = entry & ADDR_MASK;
        }
        cursor += PAGE_SIZE as u64;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::alloc::{vec, vec::Vec};

    struct Ram(Vec<[u64; ENTRIES]>);
    impl FrameMemory for Ram {
        fn alloc_frame(&mut self) -> Option<u64> {
            None
        }
        fn frame_mut(&mut self, f: u64) -> Option<&mut [u64; ENTRIES]> {
            self.0.get_mut(f as usize / PAGE_SIZE)
        }
        fn frame(&self, f: u64) -> Option<&[u64; ENTRIES]> {
            self.0.get(f as usize / PAGE_SIZE)
        }
    }
    #[test]
    fn grows_past_16_mib_without_exposing_adjacent_or_other_process_pages() {
        let mut mem = Ram(vec![[0; ENTRIES]; 5000]);
        let end = extend(512, 16 * 1024 * 1024 + 1).unwrap();
        let frames: Vec<_> = (2..2 + footprint(end).unwrap())
            .map(|p| (p * PAGE_SIZE) as u64)
            .collect();
        let start = &frames[..footprint(512).unwrap()];
        assert_eq!(publish(&mut mem, 0, 0, 512, start), Some(BASE));
        assert!(!contains(&mem, 0, BASE + 0x1fffff, 2));
        assert!(publish(&mut mem, 0, 512, end, &frames[..frames.len() - 1]).is_none());
        assert_eq!(
            publish(&mut mem, 0, 512, end, &frames),
            Some(BASE + 0x200000)
        );
        assert!(contains(&mem, 0, BASE, (end * PAGE_SIZE) as u64));
        assert!(!contains(&mem, 4096, BASE, 1));
        assert!(!contains(&mem, 0, BASE, u64::MAX));
        assert!(!contains(&mem, 0, BASE - 1, 2));
        assert_eq!(data(&frames, end), None);
    }
    #[test]
    fn tables_are_budgeted_before_mapping() {
        assert_eq!(footprint(0), Some(0));
        assert_eq!(footprint(1), Some(4));
        assert_eq!(footprint(513), Some(517));
        assert_eq!(footprint(PD + 1), Some(PD + 517));
        assert_eq!(extend(0, 0), None);
        assert_eq!(extend(CAPACITY, 1), None);
        assert_eq!(extend(1, u64::MAX), None);
    }
}
