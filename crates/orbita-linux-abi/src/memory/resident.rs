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
