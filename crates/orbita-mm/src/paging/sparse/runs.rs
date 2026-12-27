//! Walk a stopped private root once per touched page table. An extent
//! of at most 2 MiB can touch two leaf tables, even if the two parts
//! are in different PML4 slots. Never retain a reference across edits.
use super::{ADDR_MASK, FrameMemory, HUGE, PAGE, PRESENT, PRIVATE, index, path, range};
use core::ops::Range;

#[derive(Clone)]
pub(super) struct Runs(Range<u64>);

impl Runs {
    pub(super) fn new(start: u64, len: u64) -> Option<Self> {
        // Use the same alignment, overflow and private-slot checks as
        // the page iterator. The constructor never reads page tables.
        let _ = range(start, len)?;
        Some(Self(start..start + len))
    }

    pub(super) fn covering(start: u64, end: u64) -> Self {
        // A checked unaligned user interval of length LIMIT can include
        // one additional page. Keep both partial endpoints in the scan.
        debug_assert!(start < end && end <= super::END && start >= super::BASE);
        Self((start & !(PAGE - 1))..end.next_multiple_of(PAGE))
    }
}

impl Iterator for Runs {
    type Item = (u64, Range<usize>);
    fn next(&mut self) -> Option<Self::Item> {
        let at = self.0.start;
        if at >= self.0.end {
            return None;
        }
        let first = index(at, 12);
        let count = ((self.0.end - at) / PAGE).min(512 - first as u64);
        self.0.start += count * PAGE;
        Some((at, first..first + count as usize))
    }
}

#[inline]
pub(super) fn valid(value: u64) -> bool {
    value & (PRIVATE | PRESENT | HUGE) == PRIVATE | PRESENT && value & ADDR_MASK != 0
}

pub(super) fn checked(
    mem: &dyn FrameMemory,
    root: u64,
    at: u64,
    slots: Range<usize>,
    mask: u64,
) -> Option<u64> {
    let (frames, depth) = path(mem, root, at)?;
    if depth != 3 {
        return None;
    }
    mem.frame(frames[3])?[slots]
        .iter()
        .all(|&entry| valid(entry) && entry & mask == mask)
        .then_some(frames[3])
}
