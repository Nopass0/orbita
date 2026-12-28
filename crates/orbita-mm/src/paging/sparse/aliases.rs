//! Physical ownership for related private sparse address spaces. The
//! kernel supplies both roots. A caller supplies only virtual addresses.
mod pinned;
use super::super::{ENTRIES, alloc::vec::Vec};
use super::{
    ADDR_MASK, FrameMemory, PAGE, Runs, USER, WRITABLE, committed_table, index, range, runs,
};

mod program;
#[cfg(any(test, feature = "private-fork"))]
mod private_fork;

// Sparse physical groups avoid moving one vector entry per leaf on every
// release. A large contiguous executable usually uses a few hundred banks.
const BANK_PAGES: usize = 128;
#[cfg(any(test, feature = "private-fork"))]
const _: () = assert!(BANK_PAGES <= u128::BITS as usize);

struct Bank {
    base: u64,
    counts: Vec<usize>,
    #[cfg(any(test, feature = "private-fork"))]
    deferred: u128,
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
    #[cfg(any(test, feature = "private-fork"))]
    deferred: super::private::Reservations,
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
        for batch in plan.chunk_by(|a, b| bank(a.2).0 == bank(b.2).0) {
            let (base, _) = bank(batch[0].2);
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
                    #[cfg(any(test, feature = "private-fork"))]
                    deferred: 0,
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
        #[cfg(any(test, feature = "private-fork"))]
        if entry.deferred & (1u128 << page) != 0 {
            self.deferred.release();
            if entry.counts[page] == 0 {
                entry.deferred &= !(1u128 << page);
            }
        }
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
        let runs = Runs::new(start, len)?;
        let mut plan = Vec::new();
        plan.try_reserve_exact((len / PAGE) as usize).ok()?;
        for (addr, slots) in runs {
            let table = committed_table(mem, root, addr)?;
            let entries = mem.frame(table)?;
            for slot in slots {
                let entry = entries[slot];
                if !runs::valid(entry)
                    || super::private::borrowed(entry)
                    || entry & (USER | WRITABLE) != USER
                {
                    return None;
                }
                let source = entry & ADDR_MASK;
                mem.frame(source)?;
                if self.count(source) > 0 {
                    plan.push((table, slot, source));
                }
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
        self.share_inner(mem, (parked, source), (active, target), len, true)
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
        self.share_inner(
            mem,
            (source_root, source),
            (target_root, target),
            len,
            false,
        )
    }

    fn share_inner(
        &mut self,
        mem: &mut dyn FrameMemory,
        (source_root, source): (u64, u64),
        (target_root, target): (u64, u64),
        len: u64,
        import: bool,
    ) -> Option<Vec<u64>> {
        let _ = range(source, len)?;
        let _ = range(target, len)?;
        if source_root == target_root && source.abs_diff(target) < len {
            return None;
        }
        let count = (len / PAGE) as usize;
        let new_extra = self.extra.checked_add(count)?;
        let mut plan = Vec::new();
        let mut displaced = Vec::new();
        plan.try_reserve_exact(count).ok()?;
        displaced.try_reserve_exact(count).ok()?;
        // The two ranges can start at different table offsets. Stop each
        // batch at the nearer boundary and validate both leaves together.
        while plan.len() < count {
            let offset = plan.len() as u64 * PAGE;
            let (src, dst) = (source + offset, target + offset);
            let (first, slot) = (index(src, 12), index(dst, 12));
            let n = (count - plan.len()).min(ENTRIES - first.max(slot));
            let parent = committed_table(mem, source_root, src)?;
            let table = committed_table(mem, target_root, dst)?;
            let sources = &mem.frame(parent)?[first..first + n];
            let targets = &mem.frame(table)?[slot..slot + n];
            for (i, (&from, &to)) in sources.iter().zip(targets).enumerate() {
                if !runs::valid(from) || !runs::valid(to)
                    || super::private::borrowed(from | to)
                {
                    return None;
                }
                if import && (from & to & USER == 0 || to & !from & WRITABLE != 0) {
                    return None;
                }
                let frame = from & ADDR_MASK;
                let previous = to & ADDR_MASK;
                if frame == previous || self.count(previous) != 0 {
                    return None;
                }
                mem.frame(frame)?;
                mem.frame(previous)?;
                plan.push((table, slot + i, frame));
                displaced.push(previous);
            }
        }
        // Check mutable access only after all permissions have passed.
        // A source boundary can split a single destination table in two.
        for batch in plan.chunk_by(|a, b| a.0 == b.0) {
            mem.frame_mut(batch[0].0)?;
        }
        self.reserve_banks(&plan)?;
        self.publish(mem, &plan, new_extra, None);
        Some(displaced)
    }

    // Replacements preserve the destination's rights. Vacant program
    // leaves get the validated final protection on first publication.
    fn publish(
        &mut self,
        mem: &mut dyn FrameMemory,
        plan: &[(u64, usize, u64)],
        new_extra: usize,
        flags: Option<u64>,
    ) {
        // No allocation or fallible validation remains after this point.
        let mut at = 0;
        for batch in plan.chunk_by(|a, b| a.0 == b.0) {
            let entries = mem.frame_mut(batch[0].0).expect("validated sparse table");
            for &(_, slot, frame) in batch {
                let (base, page) = bank(frame);
                if self.banks[at].base != base {
                    at = self.find(base).expect("reserved sparse bank");
                }
                #[cfg(any(test, feature = "private-fork"))]
                if flags.is_some_and(super::private::borrowed) {
                    self.banks[at].deferred |= 1u128 << page;
                }
                self.banks[at].counts[page] += 1;
                self.banks[at].extra += 1;
                entries[slot] = flags.unwrap_or(entries[slot] & !ADDR_MASK) | frame;
            }
        }
        #[cfg(any(test, feature = "private-fork"))]
        if flags.is_some_and(super::private::borrowed) {
            self.deferred.reserve(plan.len());
        }
        self.extra = new_extra;
    }
}
