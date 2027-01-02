//! Private VirtualAlloc ledger. The kernel chooses every reservation's
//! address and installs only private, writable, non-executable pages.
mod query;
pub use query::WinRegion;
use super::{BASE, PAGE};
use crate::{Error, memory::Reservation};
use alloc::vec::Vec;
use core::ops::Range;

// After the private stack, in a disjoint window of the process's sparse root.
const FIRST: u64 = BASE + (64 << 20);
const END: u64 = FIRST + (128 << 20);
const GRANULARITY: u64 = 65536;

/// Windows read/write allocations. The owner must discard the process on a
/// failed page-table update, including a partial commit or release.
#[derive(Default)]
pub struct WinHeap {
    blocks: Vec<Reservation>,
    poisoned: bool,
    ia32: bool,
}

impl WinHeap {
    /// Inclusive process limits from the first image page through the
    /// private allocation window. Holes within this range stay unmapped.
    pub(crate) fn system_layout(ia32: bool) -> (u64, u64, u32) {
        let (base, end) = if ia32 {
            (super::LOW, super::END)
        } else {
            (BASE, END)
        };
        (base, end - 1, GRANULARITY as u32)
    }

    /// Select a low, private arena for a 32-bit process.
    pub fn for_program(program: &super::Program<'_>) -> Self {
        Self { ia32: program.ia32(), ..Self::default() }
    }

    /// Reserve an aligned interval without installing any page tables.
    pub fn reserve(&mut self, length: u64) -> Option<u64> {
        self.insert(length, false)
    }

    /// Allocate fresh pages. The supplied kernel operation installs private
    /// zeroed, non-executable pages and invalidates obsolete TLB entries.
    pub fn allocate(&mut self, length: u64, commit: impl FnOnce(u64, u64) -> bool) -> Option<u64> {
        let base = self.insert(length, true)?;
        if !commit(base, length.next_multiple_of(PAGE)) {
            self.poisoned = true;
            return None;
        }
        Some(base)
    }

    fn insert(&mut self, length: u64, committed: bool) -> Option<u64> {
        if self.poisoned || length == 0 || self.blocks.len() >= 128 {
            return None;
        }
        let length = length.checked_next_multiple_of(PAGE)?;
        let (mut start, limit) = if self.ia32 {
            (64 << 20, super::END)
        } else {
            (FIRST, END)
        };
        let mut pos = 0;
        for r in &self.blocks {
            if start.checked_add(length)? <= r.range.start {
                break;
            }
            start = r.range.end.next_multiple_of(GRANULARITY);
            pos += 1;
        }
        let end = start.checked_add(length).filter(|end| *end <= limit)?;
        self.blocks.try_reserve(1).ok()?;
        self.blocks
            .insert(pos, Reservation::new(start..end, committed));
        Some(start)
    }

    /// Commit a byte range belonging to exactly one live reservation. The
    /// mapper receives only missing page runs, never previously written bytes.
    pub fn commit(
        &mut self,
        address: u64,
        length: u64,
        install: impl FnMut(u64, u64) -> bool,
    ) -> Result<u64, Error> {
        if self.poisoned {
            return Err(Error::Service);
        }
        let i = self.blocks.partition_point(|r| r.range.end <= address);
        let span = self.blocks.get_mut(i).ok_or(Error::Address)?;
        let result = span.commit(address, length, install);
        if result == Err(Error::Service) {
            self.poisoned = true;
        }
        result
    }

    /// Release an entire reservation by its original base. Never issue a
    /// page-table operation for an uncommitted hole.
    pub fn release(&mut self, base: u64, mut release: impl FnMut(u64, u64) -> bool) -> bool {
        if self.poisoned {
            return false;
        }
        let Some(i) = self.blocks.iter().position(|r| r.range.start == base) else {
            return false;
        };
        for part in self.blocks[i].blocks() {
            if !release(part.start, part.end - part.start) {
                self.poisoned = true;
                return false;
            }
        }
        self.blocks.remove(i);
        true
    }

    /// Mapped ranges in address order for a suspended native application.
    pub fn blocks(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        self.blocks
            .iter()
            .flat_map(|span| span.blocks().iter().cloned())
    }

    /// May this blocked thread resume after the last operation?
    pub fn valid(&self) -> bool {
        !self.poisoned
    }

    /// Require every byte to stay in a single committed allocation.
    pub fn allows(&self, address: u64, len: usize) -> bool {
        let i = self.blocks.partition_point(|r| r.range.end <= address);
        self.valid() && self.blocks.get(i).is_some_and(|r| r.allows(address, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn win64_address_granularity_and_exact_non_aliasing_release() {
        let mut h = WinHeap::default();
        for n in [0, u64::MAX, END - FIRST + 1] {
            assert_eq!(h.allocate(n, |_, _| panic!()), None);
        }
        let a = h.allocate(1, |at, n| (at, n) == (FIRST, PAGE)).unwrap();
        let b = h
            .allocate(2 * PAGE + 1, |at, n| at == a + GRANULARITY && n == 3 * PAGE)
            .unwrap();
        assert!(h.allows(a, PAGE as usize));
        assert!(!h.allows(a + 1, PAGE as usize));
        assert!(!h.allows(a, usize::MAX));
        assert!(!h.release(b + 1, |_, _| panic!()));
        assert!(h.release(a, |at, n| at == a && n == PAGE));
        assert!(!h.allows(a, 1));
        assert!(h.allows(b, 1));
        assert!(!h.release(a, |_, _| panic!()));
        assert_eq!(h.allocate(GRANULARITY, |_, _| true), Some(a));
        assert!(!h.allows(b - 1, 2));
    }

    #[test]
    fn partial_updates_force_root_teardown_before_any_more_access() {
        for release in [true, false] {
            let mut h = WinHeap::default();
            let a = h.allocate(PAGE, |_, _| true).unwrap();
            if release {
                assert!(!h.release(a, |_, _| false));
            } else {
                assert!(h.allocate(1, |_, _| false).is_none());
            }
            assert!(!h.valid());
            assert!(!h.allows(a, 1));
            assert!(!h.release(a, |_, _| panic!()));
            assert!(h.allocate(1, |_, _| panic!()).is_none());
        }
    }

    #[test]
    fn split_commits_map_only_gaps_for_every_six_page_layout() {
        fn bits(at: u64, len: u64) -> u32 {
            assert!(at >= FIRST && len > 0 && at + len <= FIRST + 6 * PAGE);
            assert_eq!((at | len) % PAGE, 0);
            ((1 << (len / PAGE)) - 1) << ((at - FIRST) / PAGE)
        }
        for initial in 0u32..64 {
            for first in 0..6 {
                for last in first..6 {
                    let mut heap = WinHeap::default();
                    let base = heap.reserve(6 * PAGE).unwrap();
                    assert_eq!(base, FIRST);
                    for i in (0..6).rev() {
                        if initial & (1 << i) != 0 {
                            let addr = base + i * PAGE;
                            assert_eq!(
                                heap.commit(addr, 1, |a, n| (a, n) == (addr, PAGE)),
                                Ok(addr)
                            );
                        }
                    }
                    let lo = base + first * PAGE;
                    let size = (last - first + 1) * PAGE;
                    let expected = initial | bits(lo, size);
                    let mut mapped = initial;
                    assert_eq!(
                        heap.commit(lo + 17, size - 31, |a, n| {
                            let added = bits(a, n);
                            assert_eq!(mapped & added, 0);
                            mapped |= added;
                            true
                        }),
                        Ok(lo)
                    );
                    assert_eq!(mapped, expected);
                    assert_eq!(heap.commit(lo, size, |_, _| panic!()), Ok(lo));
                    assert!(heap.allows(lo, size as usize));
                    assert!(!heap.allows(base + 6 * PAGE, 1));
                    let mut seen = 0;
                    for span in heap.blocks() {
                        let mask = bits(span.start, span.end - span.start);
                        assert_eq!(seen & (mask | (mask >> 1)), 0);
                        seen |= mask;
                    }
                    assert_eq!(seen, expected);
                    assert!(heap.release(base, |at, n| {
                        let mask = bits(at, n);
                        assert_eq!(mapped & mask, mask);
                        mapped &= !mask;
                        true
                    }));
                    assert_eq!(mapped, 0);
                    assert!(heap.blocks().next().is_none());
                }
            }
        }
    }

    #[test]
    fn a_commit_cannot_cross_reservations_or_reach_released_addresses() {
        for ia32 in [true, false] {
            let mut h = WinHeap {
                ia32,
                ..WinHeap::default()
            };
            let a = h.reserve(GRANULARITY).unwrap();
            let b = h.reserve(PAGE - 1).unwrap();
            assert_eq!(b, a + GRANULARITY);
            assert!(h.blocks().next().is_none());
            assert!(!h.allows(a, 1));
            for (at, n) in [
                (0, PAGE),
                (a - 1, 2),
                (a, 0),
                (a, u64::MAX),
                (b - 1, 2),
                (b + PAGE - 1, 2),
                (u64::MAX, 1),
            ] {
                assert_eq!(h.commit(at, n, |_, _| panic!()), Err(Error::Address));
            }
            assert!(h.valid());
            assert_eq!(h.commit(b - 1, 1, |_, _| true), Ok(b - PAGE));
            assert_eq!(h.commit(b + PAGE - 1, 1, |_, _| true), Ok(b));
            assert!(!h.allows(b - 1, 2));
            assert!(!h.release(b - PAGE, |_, _| panic!()));
            assert!(h.release(a, |at, n| at == b - PAGE && n == PAGE));
            assert_eq!(h.commit(a, 1, |_, _| panic!()), Err(Error::Address));
            assert!(h.allows(b, PAGE as usize));
            assert_eq!(h.reserve(GRANULARITY), Some(a));
            assert!(!h.allows(b - 1, 1));
            assert!(h.release(a, |_, _| panic!()));
        }
    }

    #[test]
    fn reserving_the_whole_window_needs_no_frames_and_keeps_the_allocation_limit() {
        for (ia32, max) in [(true, 96 << 20), (false, 128 << 20)] {
            let mut h = WinHeap {
                ia32,
                ..WinHeap::default()
            };
            let mut size = if ia32 { 1u64 << 30 } else { 64u64 << 30 };
            while size > max {
                assert!(h.reserve(size).is_none());
                size /= 2;
            }
            let start = h.reserve(max).unwrap();
            assert!(h.allocate(1, |_, _| panic!()).is_none());
            assert!(h.blocks().next().is_none());
            assert!(h.release(start, |_, _| panic!()));
            for _ in 0..128 {
                h.reserve(1).unwrap();
            }
            assert!(h.reserve(1).is_none());
            assert_eq!(
                h.commit(start + PAGE - 1, 1, |a, n| a == start && n == PAGE),
                Ok(start)
            );
            assert!(h.valid());
        }
    }

    #[test]
    fn partial_install_or_release_beyond_the_first_extent_prevents_resume() {
        for release in [true, false] {
            let mut h = WinHeap::default();
            let a = h.reserve(5 * PAGE).unwrap();
            for i in [1, 3] {
                h.commit(a + i * PAGE, PAGE, |_, _| true).unwrap();
            }
            let mut calls = 0;
            let apply = |_: u64, _: u64| {
                calls += 1;
                calls < 2
            };
            if release {
                assert!(!h.release(a, apply));
            } else {
                assert_eq!(h.commit(a, 5 * PAGE, apply), Err(Error::Service));
            }
            assert_eq!(calls, 2);
            assert!(!h.valid());
            assert!(!h.allows(a + PAGE, 1));
            assert!(h.reserve(1).is_none());
            assert_eq!(h.commit(a, 1, |_, _| panic!()), Err(Error::Service));
            assert!(!h.release(a, |_, _| panic!()));
        }
    }
}
