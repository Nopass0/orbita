//! Guarded private stacks. Only an explicit, unbacked reservation can
//! acquire a fresh zeroed RW page. Never infer ownership from an address.
use super::{
    COMMIT, EFAULT, EINVAL, ENOMEM, FileSnapshot, MAP_BASE, Memory, PAGE, Result, down, extent, up,
};
use crate::kernel::PrimaryFault;
use core::ops::Range;

const CLUSTER: u64 = 16 * PAGE;

#[cfg(feature = "worker-pages")]
mod threads;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Initial,
    #[cfg(feature = "worker-pages")]
    Worker,
}

impl Kind {
    fn matches(self, anonymous: bool) -> bool {
        match self {
            Self::Initial => !anonymous,
            #[cfg(feature = "worker-pages")]
            Self::Worker => anonymous,
        }
    }
}

impl Memory {
    // The two inaccessible guards and the stack itself were reserved as
    // one interval. Validate the whole interval before publishing a page.
    pub(crate) fn reserve_stack(&mut self, low: u64, frame: u64) -> Result<()> {
        let len = crate::stack::SIZE;
        let top = extent(low, len)?;
        if low <= MAP_BASE || self.parked != 0 || self.stack.is_some() || frame == 0 || frame > len
        {
            return Err(EINVAL);
        }
        let guard = low - PAGE;
        let limit = extent(top, PAGE)?;
        let area = self.areas.get(self.first(guard)).ok_or(ENOMEM)?;
        if area.lo > guard
            || area.hi < limit
            || area.backed
            || area.prot != 0
            || area.anonymous
            || area.immutable
            || area.noexec
            || area.dont_fork
            || area.wipe_on_fork
            || area.shared.is_some()
            || area.file != FileSnapshot::None
            || area.stack.is_some()
            || self
                .primary_range()
                .is_some_and(|r| r.start < limit && r.end > guard)
        {
            return Err(EINVAL);
        }
        let start = top - up(frame).ok_or(EINVAL)?.max(CLUSTER);
        self.areas.try_reserve(3).map_err(|_| ENOMEM)?;
        // No metadata changes until COMMIT succeeds, including rollback of
        // any partially allocated large argument or environment frame.
        self.change(COMMIT, start, top, 3)?;
        let first = self.split(low);
        let last = self.split(start);
        self.split(top);
        if low < start {
            self.areas[first].stack = Some(Kind::Initial);
            self.areas[first].prot = 3;
            self.stack = Some(low..start);
        }
        self.areas[last].backed = true;
        self.resident.add(top - start);
        self.areas[last].prot = 3;
        Ok(())
    }

    pub(crate) fn stack_range(&self) -> Option<Range<u64>> {
        self.stack.clone()
    }

    pub(super) fn forget_stack(&mut self, at: u64, end: u64) {
        let Some(bounds) = &self.stack else { return };
        // Interior edits cannot remove both live endpoints. Shrink the
        // envelope to keep hot, already committed stack pages off the
        // deferred copy path. Never scan unrelated mappings.
        if end <= bounds.start || at >= bounds.end || (at > bounds.start && end < bounds.end) {
            return;
        }
        let areas = &self.areas[self.first(bounds.start)..self.first(bounds.end)];
        self.stack = areas
            .iter()
            .find(|a| a.stack.is_some())
            .zip(areas.iter().rev().find(|a| a.stack.is_some()))
            .map(|(first, last)| first.lo..last.hi);
    }

    // A queued child's tid must already be writable when the child first
    // runs. Do not publish an ID before the last fallible stack allocation.
    pub(crate) fn prepare_tid(&mut self, at: u64) -> Result<()> {
        let end = self.checked(at, 4, 2)?;
        self.populate_stack(at, end)
    }

    // Every possible write checks the complete logical range first. Map
    // only the touched pages and never cross a guard, hole or changed VMA.
    pub(super) fn populate_stack(&mut self, at: u64, end: u64) -> Result<()> {
        let Some(bounds) = self.stack.as_ref().filter(|s| s.start < end && at < s.end) else {
            return Ok(());
        };
        if self.parked != 0 {
            return Err(EFAULT);
        }
        let mut cursor = down(at).max(bounds.start);
        let limit = up(end).ok_or(EFAULT)?.min(bounds.end);
        while cursor < limit {
            let Some(area) = self.areas.get(self.first(cursor)).copied() else {
                return Err(EFAULT);
            };
            if area.lo > cursor {
                return Err(EFAULT);
            }
            let next = area.hi.min(limit);
            if area.stack.is_some() {
                self.commit_stack(cursor, next)?;
            }
            cursor = next;
        }
        self.forget_stack(down(at), limit);
        Ok(())
    }

    fn commit_stack(&mut self, lo: u64, hi: u64) -> Result<()> {
        let area = self.areas.get(self.first(lo)).ok_or(EFAULT)?;
        if self.parked != 0
            || lo >= hi
            || (lo | hi) & (PAGE - 1) != 0
            || !area.stack.is_some_and(|kind| kind.matches(area.anonymous))
            || area.backed
            || area.prot != 3
            || area.shared.is_some()
            || area.immutable
            || area.file != FileSnapshot::None
            || lo < area.lo
            || hi > area.hi
            || self
                .stack
                .as_ref()
                .is_none_or(|s| lo < s.start || hi > s.end)
        {
            return Err(EFAULT);
        }
        self.areas.try_reserve(2).map_err(|_| ENOMEM)?;
        self.change(COMMIT, lo, hi, 3)?;
        let first = self.split(lo);
        let last = self.split(hi);
        self.areas[first].stack = None;
        self.areas[first].backed = true;
        self.resident.add(hi - lo);
        self.merge(first, last);
        Ok(())
    }

    // A non-present write has error 6, a read 4. Neither an instruction
    // fetch nor a protection violation can create a writable mapping.
    pub(crate) fn stack_fault(&mut self, at: u64, error: u64) -> Option<PrimaryFault> {
        if !self.stack.as_ref()?.contains(&at) {
            return None;
        }
        if self.parked != 0 || !matches!(error, 4 | 6) {
            return Some(PrimaryFault::Failed);
        }
        let Some(area) = self
            .areas
            .get(self.first(at))
            .copied()
            .filter(|a| a.lo <= at)
        else {
            return Some(PrimaryFault::Denied);
        };
        if !area.permits(if error == 6 { 2 } else { 1 }) {
            return Some(PrimaryFault::Denied);
        }
        // An accessible resident mapping with a missing PTE signals a bad
        // root or a stale request. Never create pages for its replacement.
        let hi = down(at) + PAGE;
        let lo = area.lo.max(hi.saturating_sub(CLUSTER));
        let first = match self.commit_stack(lo, hi) {
            Ok(()) => lo,
            // COMMIT is atomic for this bounded request. The faulting
            // leaf alone is mandatory if the larger allocation failed.
            #[cfg(feature = "worker-pages")]
            Err(ENOMEM) if area.stack == Some(Kind::Worker) && hi - lo > PAGE => {
                if self.commit_stack(hi - PAGE, hi).is_err() {
                    return Some(PrimaryFault::Failed);
                }
                hi - PAGE
            }
            Err(_) => return Some(PrimaryFault::Failed),
        };
        self.forget_stack(first, hi);
        Some(PrimaryFault::Resolved)
    }
}

#[cfg(test)]
mod tests;
