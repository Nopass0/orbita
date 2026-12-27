//! Bound an interactive worker's time in user mode between desktop turns.
//! Input, scheduling and message handling still run on the desktop thread.
//! Never postpone a timer interrupt, even during cold process startup.

mod client;
pub use client::Client;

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

/// Data channels of isolated JavaScript workers. The document message
/// calls are dispatched separately, with the budget of the owning tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Channel {
    /// Private document messages only. No ordinary file descriptors.
    Document,
    /// Bounded stdin, stdout and stderr only. No private messages.
    Terminal,
}

impl Channel {
    /// Authorize an ordinary x86-64 call, or supply a negative ABI errno.
    /// Keep this allowlist explicit so new kernel calls are denied by default.
    pub fn syscall(self, number: u64, fd: u64) -> Result<(), i64> {
        match (self, number, fd) {
            (Self::Terminal, 0, 0) | (Self::Terminal, 1 | 20, 1 | 2) => return Ok(()),
            _ => {}
        }
        match number {
            9..=14
            | 24
            | 28
            | 39
            | 60
            | 63
            | 79
            | 89
            | 96
            | 102
            | 104
            | 107
            | 108
            | 158
            | 186
            | 201
            | 202
            | 204
            | 218
            | 228
            | 229
            | 231
            | 273
            | 302
            | 318
            | 334 => Ok(()),
            2 | 4 | 21 | 257 | 262 | 267 | 269 | 332 => Err(-2),
            0 | 1 | 3 | 5 | 16 | 20 => Err(-9),
            _ => Err(-38),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_terminal_can_access_the_three_standard_streams_in_the_right_direction() {
        for fd in [0, 1, 2, 3, 0x1_0000_0001, u64::MAX] {
            for op in [0, 1, 20] {
                assert_eq!(Channel::Document.syscall(op, fd), Err(-9));
                let allow = if op == 0 { fd == 0 } else { fd == 1 || fd == 2 };
                assert_eq!(
                    Channel::Terminal.syscall(op, fd),
                    if allow { Ok(()) } else { Err(-9) }
                );
            }
        }
    }

    #[test]
    fn ordinary_worker_calls_never_reach_mounts_sockets_cloning_or_document_messages() {
        for channel in [Channel::Terminal, Channel::Document] {
            for op in [2, 4, 21, 257, 262, 267, 269, 332] {
                assert_eq!(channel.syscall(op, 0), Err(-2));
            }
            for op in [
                41,
                42,
                56,
                57,
                59,
                165,
                234,
                435,
                0x4f52_00be,
                0x4f52_00bf,
                u64::MAX,
            ] {
                assert_eq!(channel.syscall(op, 1), Err(-38));
            }
            for op in [9, 10, 11, 12, 39, 60, 158, 228, 231, 318] {
                assert_eq!(channel.syscall(op, 0), Ok(()));
            }
        }
    }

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
