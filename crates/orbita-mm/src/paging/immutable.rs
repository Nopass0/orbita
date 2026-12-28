//! Ownership metadata for immutable, page-aligned parts of an executable.
//! Physical allocation, immutable file identity and mapping lifetimes belong
//! to the kernel. A catalogue is never constructed from a userspace page list.

use super::alloc::vec::Vec;
use super::{ADDR_MASK, PAGE_SIZE, PAGE_SIZE_2M};

const PAGE: u64 = PAGE_SIZE as u64;

struct Extent {
    start: u64,
    end: u64,
    prot: u32,
    offset: usize,
}

/// Collect the R/RX leaves of one stopped, private process. This index
/// does not yet own any pages. Discarding it cannot free private leaves.
#[derive(Default)]
pub struct ImageBuilder {
    extents: Vec<Extent>,
    frames: Vec<u64>,
}

impl ImageBuilder {
    /// Record one single-table batch in increasing virtual address order.
    /// Input must come from the allocator for this mapping, never a syscall.
    pub fn record(&mut self, start: u64, prot: u32, leaves: &[u64]) -> Option<()> {
        let bytes = u64::try_from(leaves.len()).ok()?.checked_mul(PAGE)?;
        let end = start.checked_add(bytes)?;
        if !matches!(prot, 1 | 5)
            || leaves.is_empty()
            || start % PAGE != 0
            || end > 1 << 47
            || start / PAGE_SIZE_2M != (end - 1) / PAGE_SIZE_2M
            || self.extents.last().is_some_and(|last| start < last.end)
            || leaves.iter().any(|&p| p == 0 || p & !ADDR_MASK != 0)
        {
            return None;
        }
        self.extents.try_reserve(1).ok()?;
        self.frames.try_reserve(leaves.len()).ok()?;
        let offset = self.frames.len();
        self.frames.extend_from_slice(leaves);
        self.extents.push(Extent {
            start,
            end,
            prot,
            offset,
        });
        Some(())
    }

    /// Finalize after successfully installing the entire image. Every
    /// selected frame must be unique, even across different leaf tables.
    /// On failure the original process still owns all of its mappings.
    pub fn finish(self) -> Option<ImagePages> {
        if self.frames.is_empty() {
            return None;
        }
        let mut physical = Vec::new();
        physical.try_reserve_exact(self.frames.len()).ok()?;
        physical.extend_from_slice(&self.frames);
        physical.sort_unstable();
        if physical.windows(2).any(|p| p[0] == p[1]) {
            return None;
        }
        Some(ImagePages {
            index: self,
            physical,
        })
    }
}

/// A checked immutable index. Hold it together with its source and owning
/// reference until the final root has detached its page tables.
pub struct ImagePages {
    index: ImageBuilder,
    physical: Vec<u64>,
}

impl ImagePages {
    /// Return the original leaves only for an exact match of range and
    /// final rights. The kernel must also check source identity.
    pub fn lookup(&self, start: u64, len: u64, prot: u32) -> Option<&[u64]> {
        let i = self
            .index
            .extents
            .binary_search_by_key(&start, |r| r.start)
            .ok()?;
        let r = &self.index.extents[i];
        if start.checked_add(len)? != r.end || r.prot != prot {
            return None;
        }
        self.index
            .frames
            .get(r.offset..r.offset + (len / PAGE) as usize)
    }

    /// Test a physical frame while retiring a root, including its tables.
    pub fn owns(&self, frame: u64) -> bool {
        self.physical.binary_search(&frame).is_ok()
    }

    /// Visit each owned frame exactly once when retiring the last reference.
    pub fn frames(&self) -> &[u64] {
        &self.physical
    }

    /// Reject edits that touch any shared interval. An overflowing range
    /// is unsafe even when its start is above the last mapping.
    pub fn overlaps(&self, start: u64, len: u64) -> bool {
        let Some(end) = start.checked_add(len) else {
            return true;
        };
        let i = self.index.extents.partition_point(|r| r.end <= start);
        len != 0 && self.index.extents.get(i).is_some_and(|r| r.start < end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: u64 = 80 << 39;

    #[test]
    fn exact_permissions_and_order_survive_unsorted_allocation() {
        let mut index = ImageBuilder::default();
        index.record(BASE, 5, &[9 * PAGE, PAGE]).unwrap();
        index.record(BASE + 3 * PAGE, 1, &[5 * PAGE]).unwrap();
        let image = index.finish().unwrap();
        assert_eq!(image.frames(), &[PAGE, 5 * PAGE, 9 * PAGE]);
        assert_eq!(image.lookup(BASE, 2 * PAGE, 5), Some(&[9 * PAGE, PAGE][..]));
        assert_eq!(
            image.lookup(BASE + 3 * PAGE, PAGE, 1),
            Some(&[5 * PAGE][..])
        );
        for (addr, len, rights) in [
            (BASE, PAGE, 5),
            (BASE + PAGE, PAGE, 5),
            (BASE, 2 * PAGE, 1),
            (BASE, 2 * PAGE, 3),
            (BASE + 3 * PAGE, PAGE, 5),
            (BASE, u64::MAX, 5),
        ] {
            assert!(image.lookup(addr, len, rights).is_none());
        }
        assert!(image.owns(9 * PAGE));
        assert!(!image.owns(6 * PAGE));
        assert!(!image.overlaps(BASE - PAGE, PAGE));
        assert!(!image.overlaps(BASE + 2 * PAGE, PAGE));
        assert!(!image.overlaps(BASE + 4 * PAGE, PAGE));
        assert!(!image.overlaps(BASE + 1, 0));
        assert!(image.overlaps(BASE - 1, 2));
        assert!(image.overlaps(BASE + PAGE, 2 * PAGE));
        assert!(image.overlaps(BASE + 2 * PAGE, PAGE + 1));
        assert!(image.overlaps(BASE + 3 * PAGE, PAGE));
        assert!(image.overlaps(u64::MAX, 1));
    }

    #[test]
    fn malformed_batches_and_duplicates_never_seal() {
        assert!(ImageBuilder::default().finish().is_none());
        let mut b = ImageBuilder::default();
        for rights in [0, 2, 3, 4, 6, 7, u32::MAX] {
            assert!(b.record(BASE, rights, &[PAGE]).is_none());
        }
        assert!(b.record(BASE, 1, &[]).is_none());
        assert!(b.record(BASE, 1, &[0]).is_none());
        assert!(b.record(BASE, 1, &[PAGE + 1]).is_none());
        assert!(b.record(BASE + 1, 1, &[PAGE]).is_none());
        assert!(b.record(1 << 47, 5, &[PAGE]).is_none());
        assert!(b.record(BASE - PAGE, 5, &[PAGE, 2 * PAGE]).is_none());
        b.record(BASE, 1, &[PAGE, 2 * PAGE]).unwrap();
        assert!(b.record(BASE + PAGE, 1, &[3 * PAGE]).is_none());
        b.record(BASE + PAGE_SIZE_2M, 5, &[2 * PAGE]).unwrap();
        assert!(b.finish().is_none());
    }
}
