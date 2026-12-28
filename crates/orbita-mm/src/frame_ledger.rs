//! Private frame ownership. Neither the free queue nor its links live in
//! the page supplied by an application. One block covers 64 page frames,
//! and physical holes don't require backing storage. The kernel allocates
//! this directory once, after the boot heap is available.
extern crate alloc;
use crate::{MemoryRegion, MemoryRegionKind, PAGE_SIZE};
use alloc::vec::Vec;

const PAGE: u64 = PAGE_SIZE as u64;
const BLOCK: u64 = PAGE * u64::BITS as u64;
const NONE: usize = usize::MAX;

#[derive(Debug)]
struct Block {
    start: u64,
    live: u64,
    recycled: u64,
    next: usize,
}

#[derive(Debug)]
pub(super) struct Ledger {
    blocks: Vec<Block>,
    first: usize,
    last: usize,
    #[cfg(test)]
    pub(super) lookups: usize,
}

impl Ledger {
    pub fn new(regions: &[MemoryRegion]) -> Option<Self> {
        let mut blocks = Vec::new();
        for r in regions
            .iter()
            .filter(|r| r.kind == MemoryRegionKind::Usable && r.len_bytes != 0)
        {
            let start = r.start.0 & !(BLOCK - 1);
            let end = r.start.0.checked_add(r.len_bytes)?;
            let n = usize::try_from((end - start).div_ceil(BLOCK)).ok()?;
            blocks.try_reserve(n).ok()?;
            for i in 0..n {
                blocks.push(Block {
                    start: start + BLOCK * i as u64,
                    live: 0,
                    recycled: 0,
                    next: NONE,
                });
            }
        }
        blocks.sort_unstable_by_key(|b| b.start);
        blocks.dedup_by_key(|b| b.start);
        Some(Self {
            blocks,
            first: NONE,
            last: 0,
            #[cfg(test)]
            lookups: 0,
        })
    }

    #[inline]
    fn locate(&mut self, addr: u64) -> Option<(usize, u64)> {
        #[cfg(test)]
        {
            self.lookups += 1;
        }
        if addr == 0 || addr & (PAGE - 1) != 0 {
            return None;
        }
        let start = addr & !(BLOCK - 1);
        if self.blocks.get(self.last)?.start != start {
            // Most walks are adjacent, including the release of entire page tables.
            let next = self.last + 1;
            self.last = if self.blocks.get(next).is_some_and(|b| b.start == start) {
                next
            } else {
                self.blocks.binary_search_by_key(&start, |b| b.start).ok()?
            };
        }
        Some((self.last, 1 << ((addr - start) / PAGE)))
    }

    pub fn issue(&mut self, addr: u64) -> bool {
        let Some((index, bit)) = self.locate(addr) else {
            return false;
        };
        let b = &mut self.blocks[index];
        if (b.live | b.recycled) & bit != 0 {
            return false;
        }
        b.live |= bit;
        true
    }

    pub fn owns(&mut self, addr: u64) -> bool {
        self.locate(addr)
            .is_some_and(|(i, bit)| self.blocks[i].live & bit != 0)
    }

    // Validate every bit of an ascending physical run with one lookup per
    // touched block. A missing block or even one recycled page breaks it.
    pub fn owns_run(&mut self, mut start: u64, mut pages: usize) -> bool {
        if pages == 0 || (pages as u64) > (u64::MAX - start) / PAGE {
            return false;
        }
        while pages != 0 {
            let Some((i, first)) = self.locate(start) else {
                return false;
            };
            let offset = first.trailing_zeros();
            let n = pages.min((u64::BITS - offset) as usize);
            // Shift by at most 63 even when the run fills a whole block.
            let mask = (u64::MAX >> (u64::BITS as usize - n)) << offset;
            if self.blocks[i].live & mask != mask {
                return false;
            }
            start += n as u64 * PAGE;
            pages -= n;
        }
        true
    }

    pub fn release(&mut self, addr: u64) -> bool {
        let Some((index, bit)) = self.locate(addr) else {
            return false;
        };
        let b = &mut self.blocks[index];
        if b.live & bit == 0 {
            return false;
        }
        b.live &= !bit;
        if b.recycled == 0 {
            b.next = self.first;
            self.first = index;
        }
        b.recycled |= bit;
        true
    }

    pub fn pop(&mut self) -> Option<u64> {
        let b = self.blocks.get_mut(self.first)?;
        let bit = b.recycled.trailing_zeros();
        b.recycled &= b.recycled - 1;
        b.live |= 1 << bit;
        if b.recycled == 0 {
            self.first = core::mem::replace(&mut b.next, NONE);
        }
        Some(b.start + u64::from(bit) * PAGE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PhysAddr;

    fn run(start: u64, len_bytes: u64) -> MemoryRegion {
        MemoryRegion {
            start: PhysAddr(start),
            len_bytes,
            kind: MemoryRegionKind::Usable,
        }
    }

    #[test]
    fn adjacent_runs_and_sparse_high_memory_use_one_bit_per_state() {
        let high = 1u64 << 44;
        let regions = [
            run(high, BLOCK),
            run(PAGE, PAGE),
            run(PAGE * 2, BLOCK + PAGE),
        ];
        let mut ledger = Ledger::new(&regions).unwrap();
        assert_eq!(ledger.blocks.len(), 3);
        for address in [0, PAGE + 1, high + BLOCK, high + 3, u64::MAX] {
            assert!(!ledger.issue(address));
            assert!(!ledger.owns(address));
            assert!(!ledger.release(address));
        }
        let addresses = [
            high,
            PAGE,
            2 * PAGE,
            63 * PAGE,
            BLOCK,
            64 * PAGE + PAGE,
            high + 63 * PAGE,
        ];
        for a in addresses {
            assert!(!ledger.release(a));
            assert!(ledger.issue(a));
            assert!(!ledger.issue(a));
            assert!(ledger.owns(a));
        }
        for a in addresses {
            assert!(ledger.release(a));
            assert!(!ledger.release(a));
            assert!(!ledger.issue(a));
            assert!(!ledger.owns(a));
        }
        let mut back = addresses.map(|_| ledger.pop().unwrap());
        let mut expected = addresses;
        expected.sort_unstable();
        back.sort_unstable();
        assert_eq!(back, expected);
        assert_eq!(ledger.pop(), None);
        for a in back {
            assert!(ledger.owns(a));
            assert!(ledger.release(a));
            assert_eq!(ledger.pop(), Some(a));
        }
    }

    #[test]
    fn ownership_masks_cover_each_block_and_reject_holes_and_overflow() {
        let mut ledger = Ledger::new(&[run(BLOCK, BLOCK * 3), run(BLOCK * 5, PAGE)]).unwrap();
        let at = |i| BLOCK + i * PAGE;
        for i in 0..192 {
            assert!(ledger.issue(at(i)));
        }
        assert!(ledger.issue(at(256)));
        for (start, pages, blocks) in [
            (0, 1, 1),
            (0, 64, 1),
            (0, 65, 2),
            (63, 1, 1),
            (63, 2, 2),
            (63, 65, 2),
            (63, 66, 3),
            (0, 192, 3),
        ] {
            let before = ledger.lookups;
            assert!(ledger.owns_run(at(start), pages));
            assert_eq!(ledger.lookups - before, blocks);
        }
        for missing in [0, 1, 31, 63, 64, 65, 127, 128, 191] {
            assert!(ledger.release(at(missing)));
            assert!(!ledger.owns_run(at(0), 192));
            assert!(!ledger.owns_run(at(missing), 1));
            if missing > 0 {
                assert!(ledger.owns_run(at(0), missing as usize));
            }
            assert_eq!(ledger.pop(), Some(at(missing)));
            assert!(ledger.owns_run(at(0), 192));
        }
        for missing in [16, 17, 63, 64, 80, 81] {
            assert!(ledger.release(at(missing)));
            assert_eq!(ledger.owns_run(at(17), 64), !(17..81).contains(&missing));
            assert_eq!(ledger.pop(), Some(at(missing)));
        }
        assert!(!ledger.owns_run(at(191), 66));
        assert!(!ledger.owns_run(0, 1));
        assert!(!ledger.owns_run(at(0) + 1, 1));
        assert!(!ledger.owns_run(at(0), 0));
        assert!(!ledger.owns_run(at(0), usize::MAX));
        assert!(!ledger.owns_run(u64::MAX - PAGE + 1, 1));
    }
}
