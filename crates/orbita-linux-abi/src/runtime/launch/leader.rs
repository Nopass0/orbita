//! Timed leader entries ending at a timer with zero local replies.
//! Endpoints alone cannot distinguish useful work from a busy wait.
use crate::memory::{PAGE, down};

/// One display phase of the primary leader's timer stops without local
/// replies. All durations use the existing entry clock in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeaderTimers {
    /// Paired stops have no independent wall interval. They interrupt a run.
    pub paired: u64,
    /// Runs of consecutive single-CPU entries in this phase. A syscall,
    /// reply, changed resume PC or missing comparison starts a new run.
    pub runs: u64,
    /// Runs where the previous timer PC was known but not resumed.
    pub redirected: u64,
    /// Longest run by summed entry time, excluding execution by other tasks.
    pub longest_us: u64,
    /// Longest run whose endpoints all fall in a single aligned 64-byte block.
    pub block_us: u64,
    /// Disjoint endpoint groups: identical PC, same aligned 64-byte block,
    /// same 4 KiB page, different pages. Each triple holds entries, elapsed
    /// time and the portion with a runnable sibling already queued.
    pub groups: [[u64; 3]; 4],
}

/// The previous page already lives in the bounded, invalidated sample table.
/// Keep only its offset here. No addresses enter the report.
#[derive(Default)]
pub(super) struct Runs {
    totals: LeaderTimers,
    offset: Option<u16>,
    elapsed: u64,
    block: u64,
}

impl Runs {
    pub(super) fn take(&mut self) -> LeaderTimers {
        core::mem::take(self).totals
    }

    pub(super) fn interrupt(&mut self) {
        self.offset = None;
    }

    pub(super) fn paired(&mut self) {
        self.interrupt();
        self.totals.paired = self.totals.paired.saturating_add(1);
    }

    pub(super) fn timer(
        &mut self,
        previous_page: Option<u64>,
        start: u64,
        stop: u64,
        us: u64,
        ready: bool,
    ) {
        let old = previous_page
            .zip(self.offset)
            .map(|(page, offset)| page | u64::from(offset));
        let totals = &mut self.totals;
        if old != Some(start) {
            self.elapsed = 0;
            self.block = 0;
            totals.runs = totals.runs.saturating_add(1);
            totals.redirected = totals.redirected.saturating_add(u64::from(old.is_some()));
        }
        self.offset = Some((stop % PAGE) as u16);
        self.elapsed = self.elapsed.saturating_add(us);
        totals.longest_us = totals.longest_us.max(self.elapsed);

        let index = if start == stop {
            0
        } else if start / 64 == stop / 64 {
            1
        } else if down(start) == down(stop) {
            2
        } else {
            3
        };
        if index < 2 {
            self.block = self.block.saturating_add(us);
            totals.block_us = totals.block_us.max(self.block);
        } else {
            self.block = 0;
        }
        let [count, elapsed, queued] = &mut totals.groups[index];
        *count = count.saturating_add(1);
        *elapsed = elapsed.saturating_add(us);
        if ready {
            *queued = queued.saturating_add(us);
        }
    }
}
