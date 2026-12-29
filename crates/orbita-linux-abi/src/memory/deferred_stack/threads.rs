//! A new, private MAP_STACK reservation starts with no access. libc then
//! enables RW on its suffix and leaves an inaccessible page at the bottom.
//! No signal, syscall argument or stack register can designate another VMA.
use super::*;

impl Memory {
    /// Count only the unbacked worker ranges in this process. Exclude
    /// guards, the initial stack and every page already committed.
    pub(crate) fn pending_worker_pages(&self) -> u64 {
        self.areas
            .iter()
            .filter(|a| a.stack == Some(Kind::Worker) && !a.backed)
            .map(|a| (a.hi - a.lo) / PAGE)
            .sum()
    }

    pub(crate) fn note_thread_stack(&mut self, low: u64, len: u64) {
        self.pending_thread_stack = None;
        if self.parked != 0
            || len <= PAGE + CLUSTER
            || len > PAGE + crate::stack::SIZE
            || self.stack.as_ref().is_none_or(|s| low < s.start)
        {
            return;
        }
        if let Ok(end) = extent(low, len) {
            self.pending_thread_stack = Some(low..end);
        }
    }

    // mremap accepts a single anonymous VMA. A solely physical split
    // between the deferred prefix and resident pages must not change that
    // contract. Restore ordinary backing before the original checks.
    pub(in crate::memory) fn prepare_thread_resize(&mut self, at: u64, end: u64) -> Result<()> {
        if !self.stack_overlaps(at, end) {
            return Ok(());
        }
        let parts = &self.areas[self.first(at)..];
        let affected = || parts.iter().take_while(|a| a.lo < end);
        if !affected().any(|a| a.stack == Some(Kind::Worker)) {
            return Ok(());
        }
        let first = parts[0];
        let mut next = at;
        for a in affected() {
            if a.lo > next
                || !a.anonymous
                || a.shared.is_some()
                || a.immutable
                || a.file != FileSnapshot::None
                || a.prot != 3
                || a.dont_fork != first.dont_fork
                || a.wipe_on_fork != first.wipe_on_fork
                || a.noexec != first.noexec
            {
                return Err(EFAULT);
            }
            next = a.hi;
        }
        if next < end {
            return Err(EFAULT);
        }
        self.populate_stack(at, end)
    }

    // Called after the normal mprotect checks, only for RW. A change of
    // VMA kind, guard, backing or inheritance falls back to ordinary commit.
    pub(in crate::memory) fn enable_thread_stack(
        &mut self,
        reservation: Range<u64>,
        at: u64,
        end: u64,
    ) -> Result<bool> {
        let Some(stack) = self.stack.as_ref() else {
            return Ok(false);
        };
        if self.parked != 0
            || reservation.start < stack.start
            || reservation.start + PAGE != at
            || reservation.end != end
            || end - at <= CLUSTER
            || self
                .primary_range()
                .is_some_and(|r| r.start < end && r.end > stack.start)
        {
            return Ok(false);
        }
        let Some(area) = self.areas.get(self.first(reservation.start)) else {
            return Ok(false);
        };
        if area.lo > reservation.start
            || area.hi < end
            || area.prot != 0
            || area.stack.is_some()
            || !area.anonymous
            || area.backed
            || area.dont_fork
            || area.wipe_on_fork
            || area.immutable
            || area.noexec
            || area.shared.is_some()
            || area.file != FileSnapshot::None
        {
            return Ok(false);
        }

        // Make the upper 64 KiB (TLS, TID and first frames) resident now.
        // A failed commit leaves the entire PROT_NONE reservation untouched.
        let start = end - CLUSTER;
        let bounds = stack.start..stack.end.max(start);
        self.areas.try_reserve(3).map_err(|_| ENOMEM)?;
        self.change(COMMIT, start, end, 3)?;
        let first = self.split(at);
        let last = self.split(start);
        let after = self.split(end);
        self.areas[first].stack = Some(Kind::Worker);
        self.areas[first].prot = 3;
        self.areas[last].backed = true;
        self.areas[last].prot = 3;
        self.resident.add(CLUSTER);
        self.stack = Some(bounds);
        self.merge(first, after);
        Ok(true)
    }
}
