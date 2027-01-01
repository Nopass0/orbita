//! Per-address-space accounting at VMA publication boundaries. Count
//! populated user mappings, including aliases and protected leaves, once
//! per mapped address. Reservations, page tables and kernel allocations
//! have no entry. Exchanging Memory transfers both counters with its root.

use super::{Memory, PAGE};

#[derive(Default)]
pub(super) struct Resident {
    bytes: u64,
    peak: u64,
}

impl Resident {
    pub(super) fn add(&mut self, bytes: u64) {
        debug_assert!(bytes.is_multiple_of(PAGE));
        // Disjoint VMAs are bounded by the validated user address space.
        self.bytes += bytes;
        self.peak = self.peak.max(self.bytes);
    }

    pub(super) fn remove(&mut self, bytes: u64) {
        debug_assert!(bytes.is_multiple_of(PAGE));
        self.bytes -= bytes;
    }
}

impl Memory {
    /// Resident bytes mapped into this active or parked address space, in KiB.
    pub const fn resident_kib(&self) -> u64 {
        self.resident.bytes / 1024
    }

    /// Largest resident set in KiB since this address space was created.
    /// Fork begins at the child's inherited size, excluding DONTFORK ranges.
    pub const fn peak_resident_kib(&self) -> u64 {
        self.resident.peak / 1024
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{ENOMEM, MAP_BASE};

    const KIB: u64 = PAGE / 1024;
    const AT: u64 = MAP_BASE + PAGE;

    fn check(vm: &Memory, pages: u64, peak: u64) {
        assert_eq!(vm.pages.len() as u64, pages);
        assert_eq!(vm.resident_kib(), pages * KIB);
        assert_eq!(vm.peak_resident_kib(), peak * KIB);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn dontneed_failure_before_the_first_chunk_keeps_one_reservation() {
        use crate::context::RELEASE;
        let mut vm = Memory::default();
        vm.map_as(AT, 4 * PAGE, 3, true).unwrap();
        vm.put(AT + PAGE, 37).unwrap();
        vm.protect(AT, 4 * PAGE, 0).unwrap();
        vm.page_probe = Some(|op, _, _, _| op != RELEASE);
        assert_eq!(vm.advise(AT + PAGE, 2 * PAGE, 4), Err(ENOMEM));
        vm.page_probe = None;
        assert_eq!(vm.areas.len(), 1);
        check(&vm, 4, 4);
        vm.protect(AT, 4 * PAGE, 3).unwrap();
        assert_eq!(vm.word(AT + PAGE), Ok(37));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn dontneed_failure_in_a_later_chunk_preserves_a_sparse_reservation() {
        use crate::context::{MAP_CHUNK, RELEASE};
        const CUT: u64 = AT + PAGE;
        const STOP: u64 = CUT + MAP_CHUNK;
        const LEN: u64 = MAP_CHUNK + 4 * PAGE;
        let mut vm = Memory::default();
        vm.map_as(AT, LEN, 3, true).unwrap();
        for (p, value) in [(AT, 11), (CUT, 23), (STOP, 37), (AT + LEN - PAGE, 41)] {
            vm.put(p, value).unwrap();
        }
        vm.protect(AT, LEN, 0).unwrap();
        vm.page_probe = Some(|op, at, _, _| op != RELEASE || at != STOP);
        assert_eq!(vm.advise(CUT, MAP_CHUNK + 2 * PAGE, 4), Err(ENOMEM));
        vm.page_probe = None;
        check(&vm, 4, LEN / PAGE);
        assert_eq!(vm.areas.len(), 3);
        assert!(!vm.areas[1].backed);
        assert_eq!((vm.areas[1].lo, vm.areas[1].hi), (CUT, STOP));
        assert!(vm.areas.iter().all(|a| a.anonymous && a.prot == 0));
        vm.protect(AT, LEN, 3).unwrap();
        check(&vm, LEN / PAGE, LEN / PAGE);
        assert_eq!(vm.word(AT), Ok(11));
        assert_eq!(vm.word(CUT), Ok(0));
        assert_eq!(vm.word(STOP), Ok(37));
        assert_eq!(vm.word(AT + LEN - PAGE), Ok(41));
    }

    #[test]
    fn unmap_uses_only_the_slots_needed_for_surviving_edges() {
        let mut vm = Memory::default();
        vm.map_as(AT, 6 * PAGE, 0, true).unwrap();
        vm.areas.shrink_to_fit();
        let cap = vm.areas.capacity();
        vm.release(AT, PAGE).unwrap();
        vm.release(AT + 5 * PAGE, PAGE).unwrap();
        assert_eq!(vm.areas.capacity(), cap);
        assert_eq!(vm.areas.len(), 1);
        vm.areas.reserve_exact(1);
        let cap = vm.areas.capacity();
        vm.release(AT + 2 * PAGE, PAGE + 1).unwrap();
        assert_eq!(vm.areas.capacity(), cap);
        assert_eq!(vm.areas.len(), 2);
        assert_eq!((vm.areas[0].lo, vm.areas[0].hi), (AT + PAGE, AT + 2 * PAGE));
        assert_eq!((vm.areas[1].lo, vm.areas[1].hi), (AT + 4 * PAGE, AT + 5 * PAGE));
        assert!(vm.areas.iter().all(|a| a.anonymous && !a.backed));
        check(&vm, 0, 0);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn unmap_forgets_a_released_prefix_on_failure_in_a_later_area() {
        use crate::context::RELEASE;
        use crate::memory::EFAULT;
        let mut vm = Memory::default();
        vm.map(AT, 2 * PAGE, 3).unwrap();
        vm.map(AT + 2 * PAGE, PAGE, 0).unwrap();
        vm.map(AT + 4 * PAGE, 2 * PAGE, 1).unwrap();
        vm.put(AT, 37).unwrap();
        vm.page_probe = Some(|op, at, _, _| op != RELEASE || at != AT + 4 * PAGE);
        assert_eq!(vm.release(AT + PAGE, 4 * PAGE), Err(ENOMEM));
        vm.page_probe = None;
        assert_eq!(vm.readable(AT + PAGE, 1), Err(EFAULT));
        assert_eq!(vm.word(AT), Ok(37));
        assert_eq!(vm.word(AT + 4 * PAGE), Ok(0));
        assert_eq!(vm.areas.len(), 2);
        check(&vm, 3, 4);
        assert_eq!(vm.allocate(PAGE, PAGE, 3), Ok(AT + PAGE));
        check(&vm, 4, 4);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn unmap_keeps_both_edges_on_failure_in_a_later_chunk() {
        use crate::context::{MAP_CHUNK, RELEASE};
        use crate::memory::EFAULT;
        const CUT: u64 = AT + PAGE;
        const STOP: u64 = CUT + MAP_CHUNK;
        let mut vm = Memory::default();
        vm.map(AT, MAP_CHUNK + 3 * PAGE, 3).unwrap();
        vm.put(AT, 23).unwrap();
        vm.put(STOP, 53).unwrap();
        vm.page_probe = Some(|op, at, _, _| op != RELEASE || at != STOP);
        assert_eq!(vm.release(CUT, MAP_CHUNK + 2 * PAGE), Err(ENOMEM));
        vm.page_probe = None;
        assert_eq!(vm.readable(CUT, 1), Err(EFAULT));
        assert_eq!(vm.writable(STOP - 1, 1), Err(EFAULT));
        assert_eq!(vm.word(AT), Ok(23));
        assert_eq!(vm.word(STOP), Ok(53));
        assert_eq!(vm.areas.len(), 2);
        check(&vm, 3, MAP_CHUNK / PAGE + 3);
        vm.release(CUT, MAP_CHUNK + 2 * PAGE).unwrap();
        check(&vm, 1, MAP_CHUNK / PAGE + 3);
    }

    #[test]
    fn backed_none_survives_protection_until_discard_or_release() {
        let mut vm = Memory::default();
        vm.map_as(AT, 1 << 32, 0, true).unwrap();
        check(&vm, 0, 0);
        vm.protect(AT, 3 * PAGE, 3).unwrap();
        vm.protect(AT + PAGE, PAGE, 0).unwrap();
        check(&vm, 3, 3);
        vm.advise(AT, 3 * PAGE, 4).unwrap();
        check(&vm, 2, 3);
        vm.protect(AT, 4 * PAGE, 1).unwrap();
        check(&vm, 4, 4);
        vm.release(AT, PAGE + 1).unwrap();
        check(&vm, 2, 4);
        vm.release(AT, 1 << 32).unwrap();
        check(&vm, 0, 4);
    }

    #[test]
    fn failed_protection_restores_the_previous_resident_set_and_peak() {
        let mut vm = Memory::default();
        vm.map_as(AT, 3 * PAGE, 0, true).unwrap();
        vm.protect(AT + PAGE, PAGE, 1).unwrap();
        vm.budget = Some(2);
        assert_eq!(vm.protect(AT, 3 * PAGE, 3), Err(ENOMEM));
        check(&vm, 1, 1);
        assert_eq!(vm.map(AT + 4 * PAGE, 2 * PAGE, 1), Err(ENOMEM));
        check(&vm, 1, 1);
    }

    #[test]
    fn fork_counts_child_leaves_and_exchange_preserves_separate_high_water_marks() {
        let mut vm = Memory::default();
        vm.map_as(AT, 5 * PAGE, 3, true).unwrap();
        vm.advise(AT, PAGE, 10).unwrap();
        vm.release(AT + 3 * PAGE, 2 * PAGE).unwrap();
        let mut parked = vm.fork(1).unwrap();
        check(&vm, 3, 5);
        check(&parked, 2, 2);
        vm.exchange(&mut parked).unwrap();
        vm.map(AT + 3 * PAGE, 4 * PAGE, 3).unwrap();
        vm.release(AT, 7 * PAGE).unwrap();
        check(&vm, 0, 6);
        vm.exchange(&mut parked).unwrap();
        check(&vm, 3, 5);
        check(&parked, 0, 6);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn image_publication_counts_only_complete_commits() {
        let mut vm = Memory::default();
        let at = MAP_BASE + crate::context::MAP_CHUNK - PAGE;
        vm.map(at, 3 * PAGE, 0).unwrap();
        vm.budget = Some(1);
        assert_eq!(vm.commit_image(at, 2 * PAGE, 5, b"text"), Err(ENOMEM));
        check(&vm, 0, 0);
        vm.budget = None;
        vm.commit_image(at, 2 * PAGE, 5, b"text").unwrap();
        check(&vm, 2, 2);
        vm.release(at, 3 * PAGE).unwrap();
        check(&vm, 0, 2);
    }
}
