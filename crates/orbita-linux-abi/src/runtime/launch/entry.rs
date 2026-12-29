//! Classify an already timed entry using the stop reported by the kernel.
//! Sampling uses only entry and interrupted timer PCs. Bounded history ends
//! with the monitor and never forms part of the public profile.
use super::{Active, Monitor};
use crate::{
    context::Stop,
    memory::{down, up},
    runtime::tasks::{Tasks, launch::MainWait},
};
use alloc::boxed::Box;

/// One group of successful user entries before the first accepted surface.
/// The three time fields partition this group's share of the inclusive
/// entry time. They do not measure the cost of the local calls themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryStats {
    /// Entries without a completed local reply.
    pub zero: u64,
    /// Elapsed microseconds for those entries.
    pub zero_us: u64,
    /// Entries with one to 63 completed replies.
    pub partial: u64,
    /// Elapsed microseconds for entries with a partial batch.
    pub partial_us: u64,
    /// Entries with the full 64 local replies.
    pub full: u64,
    /// Elapsed microseconds for entries with a full batch.
    pub full_us: u64,
    /// Total completed local replies across all entries in this group.
    pub local: u64,
    /// Timer samples with a preceding sample of that thread still available.
    pub compared: u64,
    /// Comparisons in which both interrupted PCs were on the same 4 KiB page.
    pub same: u64,
}

impl EntryStats {
    fn add(&mut self, completed: u16, elapsed: u64) {
        let (count, time) = match completed {
            0 => (&mut self.zero, &mut self.zero_us),
            1..=63 => (&mut self.partial, &mut self.partial_us),
            _ => (&mut self.full, &mut self.full_us),
        };
        *count = count.saturating_add(1);
        *time = time.saturating_add(elapsed);
        self.local = self.local.saturating_add(u64::from(completed));
    }
}

const SLOTS: usize = 64;

#[derive(Clone, Copy)]
struct Sample {
    pid: u64,
    tid: u64,
    page: u64,
    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    offset: u16,
}

pub(super) struct Tracker {
    // Consumed once after launch_time! returns the stop. No extra clock read.
    pub(super) elapsed: Option<u64>,
    pub(super) leader: super::leader::Runs,
    pub(super) worker_wait_us: [u64; 7],
    pub(super) queued_full_us: u64,
    pub(super) main_with_ready_peer_us: u64,
    samples: Box<[Option<Sample>; SLOTS]>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            elapsed: None,
            leader: super::leader::Runs::default(),
            worker_wait_us: [0; 7],
            queued_full_us: 0,
            main_with_ready_peer_us: 0,
            samples: Box::new([None; SLOTS]),
        }
    }
}

impl Tracker {
    pub(super) fn clear_samples(&mut self) {
        self.samples.fill(None);
        self.leader.interrupt();
    }

    fn invalidate(&mut self, pid: u64, base: u64, bytes: u64) {
        let Some(end) = up(bytes).and_then(|len| base.checked_add(len)) else {
            self.clear_samples();
            return;
        };
        for sample in self.samples.iter_mut() {
            if sample.is_some_and(|s| s.pid == pid && (base..end).contains(&s.page)) {
                *sample = None;
            }
        }
    }

    // Only successful changes reach here. mremap's third argument is the
    // new size. A change to one mapping preserves the other comparisons.
    pub(super) fn mapping(&mut self, pid: u64, n: u64, at: u64, len: u64, arg: u64, value: u64) {
        match n {
            9 => self.invalidate(pid, value, len),
            10 | 11 => self.invalidate(pid, at, len),
            25 => {
                self.invalidate(pid, at, len);
                self.invalidate(pid, value, arg);
            }
            _ => {}
        }
    }
}

impl Monitor {
    #[inline]
    pub(in super::super) fn entry(
        &mut self,
        pid: u64,
        tid: u64,
        stop: Stop,
        completed: u16,
        (start, pc): (u64, u64),
        tasks: &Tasks,
    ) {
        let Some(p) = &mut self.active else { return };
        let Some(elapsed) = p.entries.elapsed.take() else {
            return;
        };
        p.observe(
            (pid, tid),
            stop,
            completed,
            pc,
            elapsed,
            Some((tasks, start)),
        );
    }

    #[cfg(feature = "parallel-quantum")]
    pub(in super::super) fn pair_entry(
        &mut self,
        worker_tid: u64,
        worker: Stop,
        completed: u16,
        worker_pc: u64,
        leader: Stop,
        leader_pc: u64,
    ) {
        let Some(p) = &mut self.active else { return };
        let Some(elapsed) = p.entries.elapsed.take() else {
            return;
        };
        // One wall interval on the entering CPU, two independently
        // classified stops. Neither CPU's own execution time is known.
        p.observe((1, worker_tid), worker, completed, worker_pc, elapsed, None);
        p.observe((1, 1), leader, 0, leader_pc, 0, None);
    }
}

impl Active {
    fn observe(
        &mut self,
        (pid, tid): (u64, u64),
        stop: Stop,
        completed: u16,
        pc: u64,
        elapsed: u64,
        serial: Option<(&Tasks, u64)>,
    ) {
        let cause = usize::from(stop == Stop::Syscall);
        // Local replies cannot rotate or wake peers. The queue here is the
        // one this entry ran alongside, before the stopping syscall or IRQ
        // is serviced. An inactive monitor never scans the queue.
        let role = match (pid, tid) {
            (1, 1) => {
                let ready = serial.is_some_and(|(tasks, _)| tasks.has_ready_peer());
                if ready {
                    let total = &mut self.entries.main_with_ready_peer_us;
                    *total = total.saturating_add(elapsed);
                }
                if stop != Stop::Timer || completed != 0 {
                    self.entries.leader.interrupt();
                } else if let Some((_, start)) = serial {
                    let previous = self.entries.samples[tid as usize % SLOTS]
                        .filter(|s| s.pid == pid && s.tid == tid)
                        .map(|s| s.page);
                    self.entries
                        .leader
                        .timer(previous, start, pc, elapsed, ready);
                } else {
                    self.entries.leader.paired();
                }
                0
            }
            (1, _) => {
                // In a pair the leader was runnable at admission, even
                // when it occupied the active slot instead of the queue.
                let state = serial.map_or(MainWait::Queued, |(tasks, _)| tasks.main_wait());
                let total = &mut self.entries.worker_wait_us[state as usize];
                *total = total.saturating_add(elapsed);
                if state == MainWait::Queued && completed == 64 {
                    let full = &mut self.entries.queued_full_us;
                    *full = full.saturating_add(elapsed);
                }
                1
            }
            _ => 2,
        };
        let row = &mut self.report.entries[cause][role];
        row.add(completed, elapsed);
        if stop == Stop::Timer {
            let current = Sample {
                pid,
                tid,
                page: down(pc),
                #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
                offset: (pc - down(pc)) as u16,
            };
            // A collision evicts an old sample. Never compare across threads.
            let slot = &mut self.entries.samples[tid as usize % SLOTS];
            if let Some(old) = slot.replace(current)
                && old.pid == pid
                && old.tid == tid
            {
                row.compared = row.compared.saturating_add(1);
                row.same = row.same.saturating_add(u64::from(old.page == current.page));
                #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
                if let Some(t) = &mut self.touch {
                    t.compare(old.page == current.page, old.offset == current.offset);
                }
            }
        }
    }
}
