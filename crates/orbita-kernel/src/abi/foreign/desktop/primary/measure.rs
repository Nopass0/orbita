//! Test-only time inside the existing owner and page-resolution checks.
//! Only one BSP slice can enter the private gate. Keep counters local to
//! an entry, then drain the active turn into its own window before yielding.
use super::timestamp;
use core::{
    fmt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

static RECORDING: AtomicBool = AtomicBool::new(false);
static ENTRIES: AtomicU64 = AtomicU64::new(0);
static CHECKS: AtomicU64 = AtomicU64::new(0);
static CHECK_TICKS: AtomicU64 = AtomicU64::new(0);
static FAULTS: AtomicU64 = AtomicU64::new(0);
static FAULT_TICKS: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct Cost {
    enabled: bool,
    count: u64,
    ticks: u64,
}

impl Cost {
    #[inline]
    pub(super) fn measure<T>(&mut self, check: impl FnOnce() -> T) -> T {
        if !self.enabled {
            return check();
        }
        let start = timestamp();
        let result = check();
        self.ticks = self.ticks.saturating_add(timestamp().saturating_sub(start));
        self.count = self.count.saturating_add(1);
        result
    }
}

pub(super) struct Entry {
    pub(super) owner: Cost,
    pub(super) resolve: Cost,
}

impl Entry {
    pub(super) fn start() -> Self {
        let enabled = RECORDING.load(Ordering::Relaxed);
        Self {
            owner: Cost {
                enabled,
                ..Cost::default()
            },
            resolve: Cost {
                enabled,
                ..Cost::default()
            },
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if !self.owner.enabled {
            return;
        }
        // No locks, timing or accounting in the exception handler itself.
        ENTRIES.fetch_add(1, Ordering::Relaxed);
        CHECKS.fetch_add(self.owner.count, Ordering::Relaxed);
        CHECK_TICKS.fetch_add(self.owner.ticks, Ordering::Relaxed);
        if self.resolve.count != 0 {
            FAULTS.fetch_add(self.resolve.count, Ordering::Relaxed);
            FAULT_TICKS.fetch_add(self.resolve.ticks, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
pub(in crate::abi) struct OwnerTiming {
    entries: u64,
    checks: u64,
    check_ticks: u64,
    faults: u64,
    fault_ticks: u64,
}

pub(in crate::abi) struct Turn<'a>(&'a mut OwnerTiming);

impl OwnerTiming {
    pub(in crate::abi) fn turn(&mut self) -> Option<Turn<'_>> {
        RECORDING
            .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
            .ok()
            .map(|_| Turn(self))
    }

    pub(in crate::abi) fn active(&self) -> bool {
        self.entries != 0
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let take = |v: &AtomicU64| v.swap(0, Ordering::Relaxed);
        self.0.entries = self.0.entries.saturating_add(take(&ENTRIES));
        self.0.checks = self.0.checks.saturating_add(take(&CHECKS));
        self.0.check_ticks = self.0.check_ticks.saturating_add(take(&CHECK_TICKS));
        self.0.faults = self.0.faults.saturating_add(take(&FAULTS));
        self.0.fault_ticks = self.0.fault_ticks.saturating_add(take(&FAULT_TICKS));
        RECORDING.store(false, Ordering::Relaxed);
    }
}

impl fmt::Display for OwnerTiming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "compact={} entries={} checks={} check_ns={} faults={} resolve_ns={}",
            u8::from(cfg!(feature = "test-compact-owner")),
            self.entries,
            self.checks,
            crate::gui::tsc_ns(self.check_ticks),
            self.faults,
            crate::gui::tsc_ns(self.fault_ticks),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_cannot_collect_another_turn_or_a_stopped_measurement() {
        let mut a = OwnerTiming::default();
        let mut b = OwnerTiming::default();
        let turn = a.turn().unwrap();
        assert!(b.turn().is_none());
        {
            let mut entry = Entry::start();
            assert_eq!(entry.owner.measure(|| 9), 9);
            entry.resolve.measure(|| ());
            entry.owner.measure(|| ());
        }
        drop(turn);
        assert_eq!((a.entries, a.checks, a.faults), (1, 2, 1));
        assert!(!b.active());

        // Calls after the first frame, even on the same BSP, are not
        // charged to the next launch.
        Entry::start().owner.measure(|| ());
        {
            let _turn = b.turn().unwrap();
            Entry::start().owner.measure(|| ());
        }
        assert_eq!((b.entries, b.checks, b.faults), (1, 1, 0));
        assert_eq!((a.entries, a.checks, a.faults), (1, 2, 1));
    }
}
