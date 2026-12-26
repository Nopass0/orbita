//! Physical ownership for related private sparse address spaces. The
//! kernel supplies both roots. A caller supplies only virtual addresses.
use super::super::alloc::vec::Vec;
use super::{ADDR_MASK, FrameMemory, PAGE, index, leaf, range};

/// Additional references beyond the first mapping of each physical frame.
/// There is one ledger for an active sparse root and all its parked roots.
/// Only frames with at least two references are stored.
#[derive(Default)]
pub struct Aliases {
    refs: Vec<(u64, usize)>,
    extra: usize,
}

impl Aliases {
    /// Number of redundant leaves to subtract from total frame accounting.
    pub fn extra(&self) -> usize {
        self.extra
    }

    fn find(&self, frame: u64) -> Result<usize, usize> {
        self.refs.binary_search_by_key(&frame, |entry| entry.0)
    }

    /// Consume one leaf or table reference. Return true only if its frame
    /// has no remaining mappings. All unmaps and root teardown paths for
    /// this family must go through the same ledger.
    pub fn release(&mut self, frame: u64) -> bool {
        let Ok(at) = self.find(frame) else {
            return true;
        };
        self.refs[at].1 -= 1;
        if self.refs[at].1 == 0 {
            self.refs.remove(at);
        }
        self.extra -= 1;
        false
    }

    /// Import a range from another stopped root of this family. Check both
    /// complete spans before updating the ledger. Unlike a fork, this is a
    /// new mapping after exec, so protected and read-only pages may not be
    /// imported with greater user permissions.
    pub fn share_from(
        &mut self,
        mem: &mut dyn FrameMemory,
        parked: u64,
        active: u64,
        source: u64,
        target: u64,
        len: u64,
    ) -> Option<Vec<u64>> {
        if parked == active {
            return None;
        }
        for (src, dst) in range(source, len)?.zip(range(target, len)?) {
            let from = leaf(mem, parked, src)?.1;
            let to = leaf(mem, active, dst)?.1;
            if from & to & super::USER == 0 || to & !from & super::WRITABLE != 0 {
                return None;
            }
        }
        self.share(mem, parked, active, source, target, len)
    }

    /// Replace a committed destination range with additional mappings of
    /// the source frames. Rights remain independent and belong to the
    /// destination leaves. No physical frame number comes from user space.
    ///
    /// Both roots must be stopped and owned by this family. Reject aliases
    /// as destinations, absent or foreign leaves, overlaps and ranges larger
    /// than one sparse operation. Validate before mutating any leaf.
    /// The caller must invalidate the target TLB before recycling the
    /// returned, displaced destination frames.
    pub fn share(
        &mut self,
        mem: &mut dyn FrameMemory,
        source_root: u64,
        target_root: u64,
        source: u64,
        target: u64,
        len: u64,
    ) -> Option<Vec<u64>> {
        let pairs = range(source, len)?.zip(range(target, len)?);
        if source_root == target_root && source.abs_diff(target) < len {
            return None;
        }
        let count = (len / PAGE) as usize;
        let new_extra = self.extra.checked_add(count)?;
        let mut plan = Vec::new();
        let mut displaced = Vec::new();
        plan.try_reserve_exact(count).ok()?;
        displaced.try_reserve_exact(count).ok()?;
        for (src, dst) in pairs {
            let from = leaf(mem, source_root, src)?.1 & ADDR_MASK;
            let (table, entry) = leaf(mem, target_root, dst)?;
            let previous = entry & ADDR_MASK;
            if from == previous || self.find(previous).is_ok() {
                return None;
            }
            // Only page-table entries for real backing frames are accepted.
            mem.frame(from)?;
            mem.frame(previous)?;
            mem.frame_mut(table)?;
            plan.push((table, index(dst, 12), from));
            displaced.push(previous);
        }
        // No allocation or fallible validation remains after this point.
        self.refs.try_reserve(count).ok()?;
        for (table, slot, frame) in plan {
            match self.find(frame) {
                Ok(at) => self.refs[at].1 += 1,
                Err(at) => self.refs.insert(at, (frame, 1)),
            }
            let entry = &mut mem.frame_mut(table).expect("validated sparse table")[slot];
            *entry = (*entry & !ADDR_MASK) | frame;
        }
        self.extra = new_extra;
        Some(displaced)
    }
}
