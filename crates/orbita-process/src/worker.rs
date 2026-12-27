//! Bound an interactive worker's time in user mode between desktop turns.
//! Input, scheduling and message handling still run on the desktop thread.
//! Never postpone a timer interrupt, even during cold process startup.

const MILLIS: u64 = 6;
const TICKS: u8 = 8;

/// Per-process CPU allowance and cumulative counts. Each timer interrupt
/// checks an independent elapsed-time limit and an interrupt-count limit.
/// A worker can always park early on a request for input.
#[derive(Default)]
pub struct WorkerBudget {
    start: u64,
    remaining: u8,
    ticks: u64,
    yields: u64,
}

impl WorkerBudget {
    /// Start a fresh allowance after restoring the selected process.
    /// No time can be carried over from a previous turn or another tab.
    pub fn enter(&mut self, now_ms: u64) {
        self.start = now_ms;
        self.remaining = TICKS;
    }

    /// Return true when the desktop must regain control at this interrupt.
    /// A stalled, wrapped or inconsistent clock cannot grant unlimited CPU.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        self.ticks = self.ticks.saturating_add(1);
        self.remaining = self.remaining.saturating_sub(1);
        if self.remaining > 0 && now_ms.wrapping_sub(self.start) < MILLIS {
            return false;
        }
        self.remaining = 0;
        self.yields = self.yields.saturating_add(1);
        true
    }

    /// Total timer interrupts and full returns requested by those interrupts.
    pub fn counts(&self) -> (u64, u64) {
        (self.ticks, self.yields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_boundary_and_stalled_clock_leave_all_interrupts_accounted_for() {
        let mut b = WorkerBudget::default();
        assert!(b.tick(0));
        b.enter(9);
        for n in 10..15 {
            assert!(!b.tick(n));
        }
        assert!(b.tick(15));
        assert!(b.tick(11));
        assert_eq!(b.counts(), (8, 3));
        b.enter(100);
        for _ in 1..TICKS {
            assert!(!b.tick(100));
        }
        assert!(b.tick(100));
        assert_eq!(b.counts(), (8 + u64::from(TICKS), 4));
    }

    #[test]
    fn late_or_backward_ticks_cannot_increase_the_budget() {
        let mut b = WorkerBudget::default();
        b.enter(200);
        assert!(b.tick(780));
        b.enter(1000);
        assert!(b.tick(999));
        b.enter(u64::MAX - 2);
        assert!(b.tick(3));
        assert_eq!(b.counts(), (3, 3));
    }

    #[test]
    fn a_parked_worker_never_borrows_a_sibling_turn() {
        let mut a = WorkerBudget::default();
        let mut b = WorkerBudget::default();
        a.enter(12);
        assert!(!a.tick(14));
        b.enter(14);
        assert!(!b.tick(17));
        assert!(a.tick(18));
        assert!(!b.tick(19));
        a.enter(20);
        assert!(b.tick(20));
        assert!(a.tick(26));
        assert_eq!(a.counts(), (3, 2));
        assert_eq!(b.counts(), (3, 1));
    }
}
