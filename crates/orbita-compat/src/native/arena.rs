//! Private VirtualAlloc ledger. No program can choose a numeric address or
//! request executable pages. Only the kernel commits or releases the pages.
use super::{BASE, PAGE};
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
    blocks: Vec<Range<u64>>,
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

    /// Allocate fresh pages. The supplied kernel operation installs private
    /// zeroed, non-executable pages and invalidates obsolete TLB entries.
    pub fn allocate(&mut self, length: u64, commit: impl FnOnce(u64, u64) -> bool) -> Option<u64> {
        if self.poisoned || length == 0 || self.blocks.len() >= 128 {
            return None;
        }
        let length = length.checked_next_multiple_of(PAGE)?;
        let (mut start, limit) = if self.ia32 { (64 << 20, super::END) } else { (FIRST, END) };
        let mut pos = 0;
        for r in &self.blocks {
            if start.checked_add(length)? <= r.start {
                break;
            }
            start = r.end.next_multiple_of(GRANULARITY);
            pos += 1;
        }
        let end = start.checked_add(length).filter(|end| *end <= limit)?;
        self.blocks.try_reserve(1).ok()?;
        if !commit(start, length) {
            self.poisoned = true;
            return None;
        }
        self.blocks.insert(pos, start..end);
        Some(start)
    }

    /// Release only a complete allocation, by its exact original base.
    pub fn release(&mut self, base: u64, release: impl FnOnce(u64, u64) -> bool) -> bool {
        if self.poisoned {
            return false;
        }
        let Some(i) = self.blocks.iter().position(|r| r.start == base) else {
            return false;
        };
        if !release(base, self.blocks[i].end - base) {
            self.poisoned = true;
            return false;
        }
        self.blocks.remove(i);
        true
    }

    /// Mapped ranges in address order for a suspended native application.
    pub fn blocks(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        self.blocks.iter().cloned()
    }

    /// May this blocked thread resume after the last operation?
    pub fn valid(&self) -> bool {
        !self.poisoned
    }

    /// Require every byte to stay in a single committed allocation.
    pub fn allows(&self, address: u64, len: usize) -> bool {
        self.valid()
            && address.checked_add(len as u64).is_some_and(|end| {
                self.blocks
                    .iter()
                    .any(|r| r.contains(&address) && end <= r.end)
            })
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
}
