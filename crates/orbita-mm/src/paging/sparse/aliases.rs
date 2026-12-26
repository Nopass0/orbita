//! Physical ownership for related private sparse address spaces. The
//! kernel supplies both roots. A caller supplies only virtual addresses.
use super::super::alloc::vec::Vec;
use super::{ADDR_MASK, FrameMemory, PAGE, index, leaf, range};

// Sparse physical groups avoid moving one vector entry per leaf on every
// release. A large contiguous executable usually uses a few hundred banks.
const BANK_PAGES: usize = 128;

struct Bank {
    base: u64,
    counts: Vec<usize>,
    extra: usize,
}

fn bank(frame: u64) -> (u64, usize) {
    let page = frame / PAGE;
    (
        page / BANK_PAGES as u64,
        (page % BANK_PAGES as u64) as usize,
    )
}

/// Additional references beyond the first mapping of each physical frame.
/// There is one ledger for an active sparse root and all its parked roots.
/// Only frames with at least two references are stored.
#[derive(Default)]
pub struct Aliases {
    banks: Vec<Bank>,
    extra: usize,
}

impl Aliases {
    /// Number of redundant leaves to subtract from total frame accounting.
    pub fn extra(&self) -> usize {
        self.extra
    }

    fn find(&self, base: u64) -> Result<usize, usize> {
        self.banks.binary_search_by_key(&base, |entry| entry.base)
    }

    fn count(&self, frame: u64) -> usize {
        let (base, page) = bank(frame);
        self.find(base).map_or(0, |at| self.banks[at].counts[page])
    }

    // Publish only after reserving every counter. OOM must never leave an
    // empty bank, a partial ledger or references to unpublished mappings.
    fn reserve_banks(&mut self, plan: &[(u64, usize, u64)]) -> Option<()> {
        let mut pending = Vec::<Bank>::new();
        for &(_, _, frame) in plan {
            let (base, _) = bank(frame);
            if self.find(base).is_ok() {
                continue;
            }
            let Err(at) = pending.binary_search_by_key(&base, |entry| entry.base) else {
                continue;
            };
            pending.try_reserve(1).ok()?;
            let mut counts = Vec::new();
            counts.try_reserve_exact(BANK_PAGES).ok()?;
            counts.resize(BANK_PAGES, 0);
            pending.insert(
                at,
                Bank {
                    base,
                    counts,
                    extra: 0,
                },
            );
        }
        self.banks.try_reserve(pending.len()).ok()?;
        for entry in pending {
            let at = self.find(entry.base).expect_err("new sparse bank");
            self.banks.insert(at, entry);
        }
        Some(())
    }

    /// Consume one leaf or table reference. Return true only if its frame
    /// has no remaining mappings. All unmaps and root teardown paths for
    /// this family must go through the same ledger.
    pub fn release(&mut self, frame: u64) -> bool {
        let (base, page) = bank(frame);
        let Ok(at) = self.find(base) else {
            return true;
        };
        let entry = &mut self.banks[at];
        if entry.counts[page] == 0 {
            return true;
        }
        entry.counts[page] -= 1;
        entry.extra -= 1;
        if entry.extra == 0 {
            self.banks.remove(at);
        }
        self.extra -= 1;
        false
    }

    // When all mappings of one frame are within this range, leave one
    // original in place. This never retires the last reference during a
    // copy, even for repeated aliases in a single active table.
    fn private_plan(
        &self,
        mem: &dyn FrameMemory,
        root: u64,
        start: u64,
        len: u64,
    ) -> Option<Vec<(u64, usize, u64)>> {
        let pages = range(start, len)?;
        let mut plan = Vec::new();
        plan.try_reserve_exact((len / PAGE) as usize).ok()?;
        for addr in pages {
            let (table, entry) = leaf(mem, root, addr)?;
            if entry & (super::USER | super::WRITABLE) != super::USER {
                return None;
            }
            let source = entry & ADDR_MASK;
            mem.frame(source)?;
            if self.count(source) > 0 {
                plan.push((table, index(addr, 12), source));
            }
        }
        plan.sort_unstable_by_key(|&(_, _, source)| source);
        let (mut last, mut left) = (0, 0);
        plan.retain(|&(_, _, source)| {
            if source != last {
                last = source;
                left = self.count(source);
            }
            if left == 0 {
                return false;
            }
            left -= 1;
            true
        });
        Some(plan)
    }

    /// Validate all active read-only leaves and count the fresh frames
    /// needed by [Self::private_copy]. Call with the whole family stopped.
    pub fn private_count(
        &self,
        mem: &dyn FrameMemory,
        root: u64,
        start: u64,
        len: u64,
    ) -> Option<usize> {
        Some(self.private_plan(mem, root, start, len)?.len())
    }

    /// Give each active read-only leaf its own copy, preserving protections.
    /// The kernel supplies only fresh unused physical frames. Keep all roots
    /// stopped and reload the active TLB before resuming. On failure no
    /// mapping or ownership changes, so all fresh frames can be reclaimed.
    pub fn private_copy(
        &mut self,
        mem: &mut dyn FrameMemory,
        root: u64,
        start: u64,
        len: u64,
        fresh: &[u64],
    ) -> Option<()> {
        let plan = self.private_plan(mem, root, start, len)?;
        if plan.len() != fresh.len() {
            return None;
        }
        for (i, &(table, _, _)) in plan.iter().enumerate() {
            let frame = fresh[i];
            if frame == 0
                || frame & !ADDR_MASK != 0
                || self.count(frame) != 0
                || fresh[..i].contains(&frame)
            {
                return None;
            }
            mem.frame_mut(frame)?;
            mem.frame_mut(table)?;
        }
        // Only unpublished data frames can change during these copies.
        for (&(_, _, from), &to) in plan.iter().zip(fresh) {
            let bytes = *mem.frame(from)?;
            *mem.frame_mut(to)? = bytes;
        }
        for ((table, slot, from), &to) in plan.into_iter().zip(fresh) {
            let entry = &mut mem.frame_mut(table).expect("validated sparse table")[slot];
            *entry = (*entry & !ADDR_MASK) | to;
            let retired = self.release(from);
            debug_assert!(!retired);
        }
        Some(())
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
            if from == previous || self.count(previous) != 0 {
                return None;
            }
            // Only page-table entries for real backing frames are accepted.
            mem.frame(from)?;
            mem.frame(previous)?;
            mem.frame_mut(table)?;
            plan.push((table, index(dst, 12), from));
            displaced.push(previous);
        }
        self.reserve_banks(&plan)?;
        // No allocation or fallible validation remains after this point.
        for (table, slot, frame) in plan {
            let (base, page) = bank(frame);
            let at = self.find(base).expect("reserved sparse bank");
            self.banks[at].counts[page] += 1;
            self.banks[at].extra += 1;
            let entry = &mut mem.frame_mut(table).expect("validated sparse table")[slot];
            *entry = (*entry & !ADDR_MASK) | frame;
        }
        self.extra = new_extra;
        Some(displaced)
    }
}
