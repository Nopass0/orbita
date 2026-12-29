//! A bounded turn for two threads of the primary desktop process. The
//! queue remains owned by this CPU. The entry service joins both CPUs
//! before any guest memory is inspected or any syscall is dispatched.
use super::{Block, Instant, Machine, Registers, rseq};
use crate::{
    context::{self, Linux, Stop},
    kernel::PairResult,
    prelude::*,
};

#[cfg(test)]
mod tests;

const FAILED: &str = "parallel user entry failed";

#[derive(Default, PartialEq, Eq)]
pub(in crate::runtime) enum Parallel {
    #[default]
    Unset,
    Single,
    Enabled,
    Failed,
}

impl Parallel {
    pub(in crate::runtime) fn enabled(&self) -> bool {
        *self == Self::Enabled
    }
}

impl Machine<'_> {
    // Decide once, before the first user instruction. AP contention and
    // later single-threaded turns must never change a registered rseq CPU.
    pub(in crate::runtime) fn begin_parallel(
        &mut self,
        available: fn() -> bool,
    ) -> Result<(), String> {
        // A new desktop slice may have supplied input since selection.
        self.tasks.next_polled = None;
        if self.parallel == Parallel::Failed {
            return Err(FAILED.into());
        }
        if self.parallel == Parallel::Unset {
            self.parallel = Parallel::Single;
            if self.display.is_some()
                && !self.trace
                && !self.scheduler_parked
                && self.tid == 1
                && self.family.private_primary()
                && self.family.count() == 0
                && !self.tasks.has_siblings()
                && self.local.rseq.is_none()
                && available()
            {
                self.local.cpu = 1;
                self.parallel = Parallel::Enabled;
                let mask = self.affinity_mask();
                crate::runtime::system::cpu::install(&mut self.fs, mask);
            }
        }
        Ok(())
    }

    // Admit only the next ordinary frame in FIFO order. Never re-poll a
    // wait to search for a partner. An uncertain earlier wait, a signalled
    // task, a just-woken task or an I/O retry gets its normal turn first.
    fn pair_candidate(&self) -> Option<usize> {
        let tasks = &self.tasks;
        if !self.parallel.enabled()
            || tasks.pending.is_empty()
            || self.scheduler_parked
            || self.display.is_none()
            || self.trace
            || self.exit.is_some()
            || tasks.wait.is_some()
            || tasks.retry_io
            || tasks.reschedule
            || tasks.exiting.is_some()
            || tasks.terminating_signal.is_some()
            || self.family.rotate
            || !self.family.private_primary()
            || !self.family.userns().initial()
            || self.vm.slot() != 0
            || !self.local.pair_ready()
            || tasks
                .pending
                .iter()
                .any(|t| matches!(t.wait, Some(Block::Child(w)) if w.vfork()))
        {
            return None;
        }
        let i = if let Some(tid) = tasks.next_polled {
            // This same selection just tested the preceding waits. Do
            // not collect epoll edges or read a pipe a second time.
            let i = tasks.pending.iter().position(|t| t.tid == tid)?;
            if tasks.pending.iter().take(i).any(|t| t.wait.is_none()) {
                return None;
            }
            i
        } else {
            let now = Instant::now();
            tasks
                .pending
                .iter()
                .position(|t| !t.blocked_at_tick(now, &self.events))?
        };
        let next = &tasks.pending[i];
        if next.wait.is_some()
            || next.was_blocked
            || !next.local.pair_ready()
            || (self.tid == 1) == (next.tid == 1)
            || self.local.cpu != u32::from(self.tid == 1)
            || next.local.cpu != u32::from(next.tid == 1)
        {
            return None;
        }
        for local in [&self.local, &next.local] {
            if let Some(reg) = local.rseq
                && !reg.idle(&self.vm, local.cpu)
            {
                return None;
            }
        }
        Some(i)
    }

    pub(in crate::runtime) fn run_pair(&mut self, regs: &mut Registers) -> Result<bool, String> {
        self.with_pair(regs, |worker, local, leader| {
            // SAFETY: two distinct saved register sets from this private
            // process. No Rust references to guest bytes cross the entry.
            // The kernel validates both and returns only after rendezvous.
            unsafe { context::enter_pair(worker, local, leader) }
        })
    }

    fn with_pair(
        &mut self,
        regs: &mut Registers,
        enter: impl FnOnce(&mut Registers, Option<Linux>, &mut Registers) -> PairResult,
    ) -> Result<bool, String> {
        let candidate = self.pair_candidate();
        self.tasks.next_polled = None;
        let Some(i) = candidate else {
            return Ok(false);
        };
        let leader_first = self.tid == 1;
        let next_tid = self.tasks.pending[i].tid;
        let worker_tid = if leader_first { next_tid } else { self.tid };
        let labels = self.linux_labels_for(worker_tid);
        if self.should_pause() || self.expires.is_some_and(|limit| Instant::now() >= limit) {
            // Return to the deadline checks in resume without a fresh entry.
            return Ok(true);
        }
        let next = &mut self.tasks.pending[i].regs;
        let (worker, leader) = if leader_first {
            (next, &mut *regs)
        } else {
            (&mut *regs, next)
        };
        #[cfg(feature = "launch-profile")]
        let started = self.launch.start();
        let (bsp, replies, ap, cpu) = match enter(worker, labels, leader) {
            PairResult::Unavailable => return Ok(false),
            PairResult::Failed
            | PairResult::Completed { current: Stop::UserFault | Stop::Breakpoint, .. }
            | PairResult::Completed { peer: Stop::UserFault | Stop::Breakpoint, .. } => {
                self.parallel = Parallel::Failed;
                return Err(FAILED.into());
            }
            PairResult::Completed {
                current,
                local,
                peer,
                cpu,
                ..
            } => (current, local, peer, cpu),
        };
        // Count both hardware stops before a syscall can close a display
        // phase, alter executable mappings or replace the image.
        #[cfg(feature = "launch-profile")]
        if let Some(started) = started {
            self.launch
                .record(started, crate::runtime::launch::Part::Enter);
            self.launch
                .pair_entry(worker_tid, bsp, replies, worker.rip, ap, leader.rip);
        }
        if let Some(stats) = &mut self.metrics {
            stats.calls += u64::from(replies);
            stats.local += u64::from(replies);
        }
        for (stop, frame) in [(bsp, worker), (ap, leader)] {
            match stop {
                Stop::Timer => {
                    if let Some(stats) = &mut self.metrics {
                        stats.timers += 1;
                    }
                    #[cfg(feature = "launch-profile")]
                    self.launch.timer(1, frame.rip);
                }
                Stop::UserFault | Stop::Breakpoint => return Err(FAILED.into()),
                Stop::Syscall => {
                    if let Some(stats) = &mut self.metrics {
                        stats.trap(frame.rax);
                    }
                }
            }
        }
        // Both intervals elapsed before either request can read CPU totals.
        let [current_cpu, next_cpu] = if leader_first { [cpu[1], cpu[0]] } else { cpu };
        #[cfg(feature = "fork-profile")]
        {
            // Charge each hardware entry once, even when the leader ran
            // on the AP. CPU sums for overlapping intervals exceed wall time.
            self.launch.charge(1, self.tid, current_cpu);
            self.launch.charge(1, next_tid, next_cpu);
        }
        self.family.charge_cpu(&mut self.local, current_cpu);
        self.family.charge_cpu(&mut self.tasks.pending[i].local, next_cpu);
        // These stops are consumed in the original scheduling order. There
        // is no poll, yield, signal delivery or user entry between calls.
        let (first, second) = if leader_first { (ap, bsp) } else { (bsp, ap) };
        if let Err(e) = self.finish_pair(regs, i, next_tid, first, second) {
            self.parallel = Parallel::Failed;
            return Err(e);
        }
        Ok(true)
    }

    fn finish_pair(
        &mut self,
        regs: &mut Registers,
        index: usize,
        next_tid: u64,
        first: Stop,
        second: Stop,
    ) -> Result<(), String> {
        // Both turns end here. Resolve the live rseq descriptors while
        // both frames still refer to this generation and mapping set.
        self.interrupt_rseq(regs, false)
            .map_err(|e| format!("invalid thread restart information errno={e}"))?;
        let next = &mut self.tasks.pending[index];
        rseq::interrupt(&mut self.vm, next.local.rseq, &mut next.regs, false)
            .map_err(|e| format!("invalid thread restart information errno={e}"))?;

        let replaced = self.dispatch_captured(regs, first);
        if self.exit.is_some() {
            return Ok(());
        }
        if replaced {
            // Successful exec discarded every sibling along with its old
            // register image. An unsuccessful exec still owes a dispatch.
            return launch_time!(self, RotateSyscall, self.rotate(regs, false));
        }

        // A PI handoff can reorder the queue and clone can grow it.
        // Find this exact TID again. Never retain an index over dispatch.
        let i = self
            .tasks
            .pending
            .iter()
            .position(|t| t.tid == next_tid && t.wait.is_none())
            .ok_or("lost stopped thread")?;
        let next = self.tasks.pending.remove(i).ok_or("lost stopped thread")?;
        if self.tasks.exiting.take().is_none() {
            self.enqueue_current(regs);
        }
        self.activate_thread(regs, next);
        let replaced = self.dispatch_captured(regs, second);
        if self.exit.is_some() {
            return Ok(());
        }
        if replaced {
            return launch_time!(self, RotateSyscall, self.rotate(regs, false));
        }
        if first == Stop::Timer || second == Stop::Timer {
            launch_time!(self, RotateTimer, self.rotate_stopped(regs, true, true))
        } else {
            launch_time!(self, RotateSyscall, self.rotate_stopped(regs, false, true))
        }
    }

    // Returns true only if this syscall installed a new image. A deferred
    // operation retains its arguments and goes through the ordinary retry.
    fn dispatch_captured(&mut self, regs: &mut Registers, stop: Stop) -> bool {
        if stop == Stop::Timer {
            return false;
        }
        let n = regs.rax;
        let args = [regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9];
        if let Some(result) = self.dispatch(regs, args) {
            regs.rax = result.unwrap_or_else(|errno| (-i64::from(errno)) as u64);
            if n == 59 && result.is_ok() {
                return true;
            }
        }
        // The first call can signal the owner of the second before the
        // latter installs a blocking wait. Mirror Tasks::notify here so
        // that signal cannot remain trapped behind a newly parked call.
        let ready = self.local.ready_signals();
        if ready != 0
            && !matches!(self.tasks.wait, Some(Block::Signal { mask, .. }) if mask & ready != 0)
            && !matches!(self.tasks.wait, Some(Block::Child(w)) if w.vfork())
            && self.tasks.wait.take().is_some()
        {
            regs.rax = (-4i64) as u64;
        }
        false
    }
}
