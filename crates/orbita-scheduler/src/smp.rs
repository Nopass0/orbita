//! SMP scheduling policy: one run queue per CPU with affinity and balancing.
//!
//! This is the policy layer only. It decides which thread a given CPU should
//! run next and when a time slice expires; the arch layer performs the actual
//! context switch.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use orbita_threading::{CpuAffinity, ThreadId};

use crate::contract::{ScheduleDecision, Scheduler};
use crate::priority::PriorityClass;
use crate::round_robin::RoundRobinScheduler;

/// Placement policy remembered for a runnable thread.
#[derive(Debug, Copy, Clone)]
struct Placement {
    priority: PriorityClass,
    affinity: CpuAffinity,
}

struct Cpu {
    queue: RoundRobinScheduler,
    current: Option<ThreadId>,
    /// Ticks left in the current time slice.
    budget: u32,
}

/// Per-CPU preemptive round-robin over priority classes.
pub struct SmpScheduler {
    cpus: Vec<Cpu>,
    placement: BTreeMap<ThreadId, Placement>,
    time_slice: u32,
}

impl SmpScheduler {
    /// Create `cpus` run queues; each time slice lasts `time_slice` ticks.
    pub fn new(cpus: u32, time_slice: u32) -> Self {
        let count = cpus.max(1) as usize;
        let mut queues = Vec::with_capacity(count);
        for _ in 0..count {
            queues.push(Cpu {
                queue: RoundRobinScheduler::new(),
                current: None,
                budget: 0,
            });
        }
        Self {
            cpus: queues,
            placement: BTreeMap::new(),
            time_slice: time_slice.max(1),
        }
    }

    /// Number of CPUs in this scheduler.
    pub fn cpu_count(&self) -> usize {
        self.cpus.len()
    }

    /// Runnable threads queued on one CPU (not counting its current thread).
    pub fn load(&self, cpu: u32) -> usize {
        self.cpus
            .get(cpu as usize)
            .map_or(0, |state| state.queue.len() + usize::from(state.current.is_some()))
    }

    fn allowed(&self, affinity: CpuAffinity, cpu: usize) -> bool {
        match affinity {
            CpuAffinity::Any => true,
            CpuAffinity::BootstrapCpu => cpu == 0,
            CpuAffinity::Exact(target) => cpu == target as usize,
        }
    }

    /// Least loaded CPU allowed by `affinity` (ties choose the lowest index).
    fn choose_cpu(&self, affinity: CpuAffinity) -> usize {
        let mut best = 0;
        let mut best_load = usize::MAX;
        for cpu in 0..self.cpus.len() {
            if !self.allowed(affinity, cpu) {
                continue;
            }
            let load = self.load(cpu as u32);
            if load < best_load {
                best = cpu;
                best_load = load;
            }
        }
        best
    }

    /// Make `thread` runnable according to its priority and affinity.
    pub fn spawn(&mut self, thread: ThreadId, priority: PriorityClass, affinity: CpuAffinity) {
        let cpu = self.choose_cpu(affinity);
        self.placement.insert(thread, Placement { priority, affinity });
        self.cpus[cpu].queue.enqueue(thread, priority);
    }

    /// Place a thread on an explicit CPU (wake-up or manual migration).
    pub fn spawn_on(&mut self, thread: ThreadId, priority: PriorityClass, cpu: u32) {
        self.placement.insert(thread, Placement { priority, affinity: CpuAffinity::Any });
        if let Some(state) = self.cpus.get_mut(cpu as usize) {
            state.queue.enqueue(thread, priority);
        }
    }

    /// Pick what `cpu` runs next. An already running thread keeps the CPU
    /// until [`Self::tick`] expires its slice or it yields/blocks.
    pub fn schedule(&mut self, cpu: u32) -> ScheduleDecision {
        let Some(state) = self.cpus.get_mut(cpu as usize) else {
            return ScheduleDecision::idle();
        };
        if state.current.is_some() {
            return ScheduleDecision::run(state.current.expect("checked"));
        }
        let decision = state.queue.next();
        if let Some(thread) = decision.next {
            state.current = Some(thread);
            state.budget = self.time_slice;
        }
        decision
    }

    /// Account one timer tick on `cpu`. Returns the newly selected thread when
    /// the slice expired, or `None` while the current thread keeps running.
    pub fn tick(&mut self, cpu: u32) -> Option<ThreadId> {
        let Some(state) = self.cpus.get_mut(cpu as usize) else {
            return None;
        };
        if state.current.is_none() {
            return self.schedule(cpu).next;
        }
        if state.budget > 1 {
            state.budget -= 1;
            return None;
        }
        let current = state.current.take().expect("checked");
        state.budget = 0;
        if let Some(placement) = self.placement.get(&current) {
            state.queue.enqueue(current, placement.priority);
        }
        self.schedule(cpu).next
    }

    /// Voluntarily give up the CPU; the caller becomes runnable again at the
    /// back of its priority queue.
    pub fn yield_now(&mut self, cpu: u32) -> ScheduleDecision {
        let Some(state) = self.cpus.get_mut(cpu as usize) else {
            return ScheduleDecision::idle();
        };
        if let Some(current) = state.current.take() {
            if let Some(placement) = self.placement.get(&current) {
                state.queue.enqueue(current, placement.priority);
            }
        }
        state.budget = 0;
        self.schedule(cpu)
    }

    /// The current thread blocked (I/O, mutex, join); take it off the CPU.
    pub fn block_current(&mut self, cpu: u32) {
        if let Some(state) = self.cpus.get_mut(cpu as usize) {
            state.current = None;
            state.budget = 0;
        }
    }

    /// Remember a thread's placement again after it unblocked.
    pub fn wake(&mut self, thread: ThreadId, cpu: u32) {
        let Some(placement) = self.placement.get(&thread).copied() else {
            return;
        };
        if let Some(state) = self.cpus.get_mut(cpu as usize) {
            state.queue.enqueue(thread, placement.priority);
        }
    }

    /// Move runnable threads from busy CPUs to idle ones. Returns the number
    /// migrated. Only `Any`-affinity threads move.
    pub fn balance(&mut self) -> usize {
        let mut migrated = 0;
        for target in 0..self.cpus.len() {
            if self.load(target as u32) != 0 {
                continue;
            }
            for donor in 0..self.cpus.len() {
                if donor == target || self.cpus[donor].queue.len() <= 1 {
                    continue;
                }
                let Some((thread, priority)) = self.cpus[donor].queue.take_one() else {
                    continue;
                };
                let affinity = self.placement.get(&thread).map_or(CpuAffinity::Any, |p| p.affinity);
                if !self.allowed(affinity, target) {
                    self.cpus[donor].queue.enqueue(thread, priority);
                    continue;
                }
                self.cpus[target].queue.enqueue(thread, priority);
                migrated += 1;
                break;
            }
        }
        migrated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_threading::ThreadId;

    fn id(value: u64) -> ThreadId {
        ThreadId(value)
    }

    #[test]
    fn spreads_runnable_threads_over_idle_cpus() {
        let mut scheduler = SmpScheduler::new(4, 5);
        for value in 1..=4 {
            scheduler.spawn(id(value), PriorityClass::Normal, CpuAffinity::Any);
        }
        assert_eq!(scheduler.load(0), 1);
        assert_eq!(scheduler.load(1), 1);
        assert_eq!(scheduler.load(2), 1);
        assert_eq!(scheduler.load(3), 1);
    }

    #[test]
    fn affinity_restricts_placement() {
        let mut scheduler = SmpScheduler::new(4, 5);
        scheduler.spawn(id(1), PriorityClass::Normal, CpuAffinity::Exact(2));
        scheduler.spawn(id(2), PriorityClass::High, CpuAffinity::BootstrapCpu);
        assert_eq!(scheduler.load(0), 1);
        assert_eq!(scheduler.load(2), 1);
        assert_eq!(scheduler.load(1), 0);
    }

    #[test]
    fn time_slice_rotates_the_queue() {
        let mut scheduler = SmpScheduler::new(1, 2);
        scheduler.spawn(id(1), PriorityClass::Normal, CpuAffinity::Any);
        scheduler.spawn(id(2), PriorityClass::Normal, CpuAffinity::Any);
        assert_eq!(scheduler.schedule(0).next, Some(id(1)));
        assert_eq!(scheduler.tick(0), None); // one tick left
        assert_eq!(scheduler.tick(0), Some(id(2))); // slice expired
        assert_eq!(scheduler.tick(0), None);
        assert_eq!(scheduler.tick(0), Some(id(1)));
    }

    #[test]
    fn higher_priority_runs_first() {
        let mut scheduler = SmpScheduler::new(1, 1);
        scheduler.spawn(id(1), PriorityClass::Low, CpuAffinity::Any);
        scheduler.spawn(id(2), PriorityClass::High, CpuAffinity::Any);
        assert_eq!(scheduler.schedule(0).next, Some(id(2)));
        // A lower-priority thread never preempts the only High thread.
        assert_eq!(scheduler.tick(0), Some(id(2)));
        scheduler.block_current(0);
        assert_eq!(scheduler.schedule(0).next, Some(id(1)));
    }

    #[test]
    fn yield_requeues_at_the_back() {
        let mut scheduler = SmpScheduler::new(1, 5);
        scheduler.spawn(id(1), PriorityClass::Normal, CpuAffinity::Any);
        scheduler.spawn(id(2), PriorityClass::Normal, CpuAffinity::Any);
        assert_eq!(scheduler.schedule(0).next, Some(id(1)));
        assert_eq!(scheduler.yield_now(0).next, Some(id(2)));
    }

    #[test]
    fn blocking_releases_the_cpu_until_wake() {
        let mut scheduler = SmpScheduler::new(1, 5);
        scheduler.spawn(id(1), PriorityClass::Normal, CpuAffinity::Any);
        assert_eq!(scheduler.schedule(0).next, Some(id(1)));
        scheduler.block_current(0);
        assert_eq!(scheduler.schedule(0).next, None);
        scheduler.wake(id(1), 0);
        assert_eq!(scheduler.schedule(0).next, Some(id(1)));
    }

    #[test]
    fn balancing_fills_an_idle_cpu() {
        let mut scheduler = SmpScheduler::new(2, 5);
        scheduler.spawn_on(id(1), PriorityClass::Normal, 0);
        scheduler.spawn_on(id(2), PriorityClass::Normal, 0);
        assert_eq!(scheduler.load(0), 2);
        assert_eq!(scheduler.load(1), 0);
        assert_eq!(scheduler.balance(), 1);
        assert_eq!(scheduler.load(0), 1);
        assert_eq!(scheduler.load(1), 1);
    }

    #[test]
    fn balancing_never_violates_affinity() {
        let mut scheduler = SmpScheduler::new(2, 5);
        scheduler.spawn(id(1), PriorityClass::Normal, CpuAffinity::Exact(0));
        scheduler.spawn(id(2), PriorityClass::Normal, CpuAffinity::Exact(0));
        assert_eq!(scheduler.balance(), 0);
        assert_eq!(scheduler.load(0), 2);
        assert_eq!(scheduler.load(1), 0);
    }
}
