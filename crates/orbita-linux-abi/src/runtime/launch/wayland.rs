//! Sample the existing cumulative counters only when a display milestone
//! is reached. The process is stopped throughout a display pump, so two
//! milestones in one pump have no intervening execution.
use super::{Active, Monitor};
use crate::runtime::metrics::Frames;

/// One interval of the first frame's execution, across the private display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaylandStats {
    /// Inclusive entry microseconds for the leader, its workers and children.
    /// Paired wall time is charged once to the BSP worker.
    pub role_us: [u64; 3],
    /// Partition of worker entry microseconds by the primary leader's
    /// recorded state. The buckets are runnable, futex (including PI), poll
    /// or epoll, local or audio I/O, sleep, other wait and absent, in order.
    /// No deadlines or descriptors are rechecked to classify a wait.
    /// A leader admitted in the same turn counts as runnable.
    pub worker_wait_us: [u64; 7],
    /// Worker entry microseconds with a full local reply batch while the
    /// leader was queued. This is a subset of `worker_wait_us[0]`.
    pub queued_full_us: u64,
    /// Leader entry microseconds with at least one runnable sibling queued.
    pub main_with_ready_peer_us: u64,
    /// Primary leader entries ending at a timer without local replies.
    pub leader_timers: super::LeaderTimers,
    /// Entries interrupted by the timer.
    pub timers: u64,
    /// Entries stopped by a syscall requiring the scheduler.
    pub syscalls: u64,
    /// Successful in-place replies within these entries.
    pub local: u64,
    /// Subset of timers in the primary program, including static libraries.
    pub client: u64,
}

impl WaylandStats {
    fn snapshot(active: &Active) -> Self {
        let report = &active.report;
        let mut totals = Self {
            worker_wait_us: active.entries.worker_wait_us,
            queued_full_us: active.entries.queued_full_us,
            main_with_ready_peer_us: active.entries.main_with_ready_peer_us,
            client: report.client,
            ..Self::default()
        };
        for (group, count) in report
            .entries
            .iter()
            .zip([&mut totals.timers, &mut totals.syscalls])
        {
            for (row, time) in group.iter().zip(&mut totals.role_us) {
                *time = time
                    .saturating_add(row.zero_us)
                    .saturating_add(row.partial_us)
                    .saturating_add(row.full_us);
                *count = count
                    .saturating_add(row.zero)
                    .saturating_add(row.partial)
                    .saturating_add(row.full);
                totals.local = totals.local.saturating_add(row.local);
            }
        }
        totals
    }

    fn subtract(&mut self, earlier: Self) {
        for (time, prior) in self.role_us.iter_mut().zip(earlier.role_us) {
            *time -= prior;
        }
        for (time, prior) in self.worker_wait_us.iter_mut().zip(earlier.worker_wait_us) {
            *time -= prior;
        }
        self.queued_full_us -= earlier.queued_full_us;
        self.main_with_ready_peer_us -= earlier.main_with_ready_peer_us;
        self.timers -= earlier.timers;
        self.syscalls -= earlier.syscalls;
        self.local -= earlier.local;
        self.client -= earlier.client;
    }
}

impl Active {
    fn close_phases(&mut self, end: usize) {
        if self.closed_phases < end {
            let totals = WaylandStats::snapshot(self);
            self.report.by_wayland[self.closed_phases..end].fill(totals);
            // Runs are phase-local, not cumulative. A single pump can
            // close several phases with no execution after the first.
            self.report.by_wayland[self.closed_phases].leader_timers = self.entries.leader.take();
            self.closed_phases = end;
        }
    }

    pub(super) fn finish_phases(&mut self) {
        self.close_phases(self.report.by_wayland.len());
        let rows = &mut self.report.by_wayland;
        for index in (1..rows.len()).rev() {
            let previous = rows[index - 1];
            rows[index].subtract(previous);
        }
    }
}

impl Monitor {
    pub(in super::super) fn wayland(&mut self, frames: &Frames) {
        let Some(p) = &mut self.active else { return };
        // These observations are display-wide. A connection may disappear
        // before any top-level is created, and a snapshot may be replaced.
        if frames.commits != 0 {
            p.close_phases(3);
        } else if frames.initial_configure {
            p.close_phases(2);
        } else if frames.connected != 0 {
            p.close_phases(1);
        }
    }
}
