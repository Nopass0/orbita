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
        })
    }

    #[inline]
    fn locate(&mut self, addr: u64) -> Option<(usize, u64)> {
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
}
