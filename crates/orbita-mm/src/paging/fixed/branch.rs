//! Low mappings of a second ET_EXEC image in the same stopped runtime.
//! Only the active directory is changed on a switch. Inactive tables and
//! private backing stay outside the entire leased interval.
use super::*;

fn owned(frame: u64) -> bool {
    frame != 0 && frame & !ADDR_MASK == 0 && !(BASE..END).contains(&frame)
}

fn pages(start: u64, len: u64) -> Option<core::iter::StepBy<core::ops::Range<u64>>> {
    if start < BASE || len == 0 || len > SIZE || (start | len) & (PAGE_SIZE as u64 - 1) != 0 {
        return None;
    }
    let end = start.checked_add(len).filter(|&end| end <= END)?;
    Some((start..end).step_by(PAGE_SIZE))
}

impl Overlay {
    /// Build a detached set of tables. The caller supplies TABLES unique
    /// fresh frames, holds the same lease and keeps the root stopped.
    /// `active` is the current overlay, if the root already shows one.
    pub fn branch(
        mem: &mut dyn FrameMemory,
        root: u64,
        _lease: &Lease,
        frames: &[u64],
        active: Option<&Self>,
    ) -> Option<Self> {
        Self::detached(mem, root, frames, active)
    }

    pub(super) fn detached(
        mem: &mut dyn FrameMemory,
        root: u64,
        frames: &[u64],
        active: Option<&Self>,
    ) -> Option<Self> {
        let dir = directory(mem, root)?;
        if frames.len() != TABLES || active.is_some_and(|a| a.dir != dir || a.slots.len() != TABLES)
        {
            return None;
        }
        let mut slots = Vec::new();
        slots.try_reserve_exact(TABLES).ok()?;
        for (i, &table) in frames.iter().enumerate() {
            if !owned(table) {
                return None;
            }
            let base = BASE + i as u64 * SIZE;
            let entry = mem.frame(dir)?[FIRST + i];
            let original = if let Some(old) = active {
                if entry & (ADDR_MASK | HUGE | MAP) != old.slots[i].1 | MAP {
                    return None;
                }
                old.slots[i].0
            } else {
                if entry & (ADDR_MASK | HUGE | USER | PRESENT | WRITABLE)
                    != base | HUGE | PRESENT | WRITABLE
                {
                    return None;
                }
                entry
            };
            for (j, e) in mem.frame_mut(table)?.iter_mut().enumerate() {
                *e = (base + (j * PAGE_SIZE) as u64) | PRESENT | WRITABLE;
            }
            slots.push((original, table));
        }
        Some(Self {
            dir,
            slots,
            shadows: Vec::new(),
            independent: true,
        })
    }

    /// True when commits must supply one fresh frame for each new leaf.
    pub fn is_branch(&self) -> bool {
        self.independent
    }

    /// Count the frames required for a fresh private range. The bounds
    /// check comes before any allocation in the calling scheduler.
    pub fn branch_count(&self, start: u64, len: u64) -> Option<usize> {
        let range = pages(start, len)?;
        let i = self.shadows.partition_point(|&(a, _)| a < start);
        if !self.independent || self.shadows.get(i).is_some_and(|&(a, _)| a < start + len) {
            return None;
        }
        Some(range.size_hint().0)
    }

    /// Commit a fresh range, either zeroed with `prot`, or duplicated
    /// with exact source permissions. The caller supplies exclusive frames
    /// outside the lease and frees them all on failure. No user-visible
    /// entry is published until the entire batch has been validated.
    pub fn populate(
        &mut self,
        mem: &mut dyn FrameMemory,
        start: u64,
        len: u64,
        frames: &[u64],
        prot: impl Into<Protection>,
        source: Option<&Self>,
    ) -> Option<()> {
        let flags = prot.into().flags()?;
        let count = self.branch_count(start, len)?;
        if count != frames.len()
            || source.is_some_and(|s| {
                s.slots.len() != TABLES || self.dir != s.dir || self.slots[0].1 == s.slots[0].1
            })
        {
            return None;
        }
        let mut ready = Vec::new();
        ready.try_reserve_exact(count).ok()?;
        self.shadows.try_reserve(count).ok()?;
        for (at, &frame) in pages(start, len)?.zip(frames) {
            let (table, j) = self.slot(at)?;
            let dest = mem.frame(table)?[j];
            if !owned(frame) || dest & (ADDR_MASK | PRIVATE | USER | PRESENT) != at | PRESENT {
                return None;
            }
            let bits = if let Some(src) = source {
                let (f, k) = src.slot(at)?;
                let leaf = mem.frame(f)?[k];
                if leaf & (PRESENT | PRIVATE) != PRESENT | PRIVATE {
                    return None;
                }
                let backing = src
                    .shadows
                    .binary_search_by_key(&at, |p| p.0)
                    .ok()
                    .map(|i| src.shadows[i].1);
                if src.independent && backing.is_none() || leaf & ADDR_MASK != backing.unwrap_or(at)
                {
                    return None;
                }
                let data = *mem.frame(leaf & ADDR_MASK)?;
                *mem.frame_mut(frame)? = data;
                leaf & (USER | WRITABLE | NO_EXEC)
            } else {
                mem.frame_mut(frame)?.fill(0);
                flags & (USER | WRITABLE | NO_EXEC)
            };
            ready.push((at, frame, bits));
        }
        for &(at, frame, bits) in &ready {
            let (table, j) = self.slot(at)?;
            mem.frame_mut(table).expect("validated private table")[j] =
                frame | PRESENT | PRIVATE | bits;
        }
        let i = self.shadows.partition_point(|&(a, _)| a < start);
        self.shadows
            .extend(ready.into_iter().map(|(at, frame, _)| (at, frame)));
        self.shadows[i..].rotate_right(count);
        Some(())
    }

    /// Return backing from a released branch range. The caller must
    /// invalidate the root before making the returned frames reusable.
    pub fn reclaim(&mut self, mem: &mut dyn FrameMemory, start: u64, len: u64) -> Option<Vec<u64>> {
        let _ = pages(start, len)?;
        if !self.independent {
            return None;
        }
        let begin = self.shadows.partition_point(|&(a, _)| a < start);
        let end = self.shadows.partition_point(|&(a, _)| a < start + len);
        let mut frames = Vec::new();
        frames.try_reserve_exact(end - begin).ok()?;
        self.set(mem, start, len, Operation::Release)?;
        for &(at, frame) in &self.shadows[begin..end] {
            let (table, j) = self.slot(at)?;
            mem.frame_mut(table).expect("released private table")[j] = at | PRESENT | WRITABLE;
            frames.push(frame);
        }
        self.shadows.drain(begin..end);
        Some(frames)
    }
}
