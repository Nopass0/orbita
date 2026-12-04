//! Per-CPU ready queues with local-first dispatch and rotating work stealing.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use orbita_threading::{CpuAffinity, ThreadId};

use crate::runqueue::ReadyQueue;
use crate::{PriorityClass, ScheduleDecision};

/// Why a thread could not be queued or dispatched on a CPU.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    /// The requested logical CPU index is outside the configured topology.
    UnknownCpu(usize),
    /// The thread is already waiting to be dispatched.
    AlreadyQueued(ThreadId),
}

struct ReadyThread {
    id: ThreadId,
    migratable: bool,
}

struct CpuQueue {
    ready: ReadyQueue<ReadyThread>,
    next_victim: usize,
}

/// Ready-queue policy for a fixed set of logical CPUs, numbered from zero.
///
/// Each CPU dispatches local work first, in priority order and FIFO within a
/// priority. An empty CPU visits other queues in rotating order and can take
/// an unpinned thread from the back of the highest eligible priority queue.
/// The caller owns synchronization, context switching and thread lifecycle.
pub struct PerCpuScheduler {
    cpus: Vec<CpuQueue>,
    queued: BTreeSet<ThreadId>,
}

impl PerCpuScheduler {
    /// Create empty queues for `cpu_count` logical CPUs. CPU zero is the BSP.
    pub fn new(cpu_count: NonZeroUsize) -> Self {
        let cpu_count = cpu_count.get();
        let cpus = (0..cpu_count)
            .map(|cpu| CpuQueue {
                ready: ReadyQueue::new(),
                next_victim: (cpu + 1) % cpu_count,
            })
            .collect();
        Self {
            cpus,
            queued: BTreeSet::new(),
        }
    }

    /// Make a thread runnable. `preferred_cpu` places threads with
    /// [`CpuAffinity::Any`]; pinned threads go directly to their assigned CPU.
    pub fn enqueue(
        &mut self,
        thread: ThreadId,
        priority: PriorityClass,
        affinity: CpuAffinity,
        preferred_cpu: usize,
    ) -> Result<(), QueueError> {
        let cpu = self.target_cpu(affinity, preferred_cpu)?;
        if !self.queued.insert(thread) {
            return Err(QueueError::AlreadyQueued(thread));
        }
        self.cpus[cpu].ready.push(
            ReadyThread {
                id: thread,
                migratable: affinity == CpuAffinity::Any,
            },
            priority,
        );
        Ok(())
    }

    /// Validate placement and return the CPU that would receive a ready thread.
    /// A pinned thread's affinity takes precedence over `preferred_cpu`.
    pub fn target_cpu(
        &self,
        affinity: CpuAffinity,
        preferred_cpu: usize,
    ) -> Result<usize, QueueError> {
        let cpu = match affinity {
            CpuAffinity::Any => preferred_cpu,
            CpuAffinity::BootstrapCpu => 0,
            CpuAffinity::Exact(cpu) => cpu as usize,
        };
        if cpu < self.cpus.len() {
            Ok(cpu)
        } else {
            Err(QueueError::UnknownCpu(cpu))
        }
    }

    /// Pop local work, or steal movable work if this CPU's queue is empty.
    pub fn next_on(&mut self, cpu: usize) -> Result<ScheduleDecision, QueueError> {
        let queue = self.cpus.get_mut(cpu).ok_or(QueueError::UnknownCpu(cpu))?;
        let next = queue.ready.pop().or_else(|| self.steal(cpu));
        match next {
            Some(thread) => {
                self.queued.remove(&thread.id);
                Ok(ScheduleDecision::run(thread.id))
            }
            None => Ok(ScheduleDecision::idle()),
        }
    }

    /// Count all runnable threads currently waiting in the queues.
    pub fn len(&self) -> usize {
        self.queued.len()
    }

    /// Whether all ready queues are empty.
    pub fn is_empty(&self) -> bool {
        self.queued.is_empty()
    }

    fn steal(&mut self, cpu: usize) -> Option<ReadyThread> {
        let cpu_count = self.cpus.len();
        let mut candidate = self.cpus[cpu].next_victim;
        for _ in 0..cpu_count {
            let victim = candidate;
            candidate = (victim + 1) % cpu_count;
            if victim != cpu
                && let Some(thread) = self.cpus[victim].ready.steal(|thread| thread.migratable)
            {
                self.cpus[cpu].next_victim = candidate;
                return Some(thread);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scheduler(cpus: usize) -> PerCpuScheduler {
        PerCpuScheduler::new(NonZeroUsize::new(cpus).unwrap())
    }

    #[test]
    fn local_work_runs_first_in_priority_and_fifo_order() {
        let mut sched = scheduler(2);
        sched
            .enqueue(ThreadId(1), PriorityClass::Normal, CpuAffinity::Any, 0)
            .unwrap();
        sched
            .enqueue(ThreadId(2), PriorityClass::Normal, CpuAffinity::Any, 0)
            .unwrap();
        sched
            .enqueue(ThreadId(3), PriorityClass::High, CpuAffinity::Any, 0)
            .unwrap();
        sched
            .enqueue(ThreadId(4), PriorityClass::Realtime, CpuAffinity::Any, 1)
            .unwrap();
        for id in [3, 1, 2, 4] {
            assert_eq!(sched.next_on(0), Ok(ScheduleDecision::run(ThreadId(id))));
        }
        assert!(sched.is_empty());
    }

    #[test]
    fn stealing_preserves_cpu_affinity() {
        let mut sched = scheduler(3);
        sched
            .enqueue(
                ThreadId(1),
                PriorityClass::Realtime,
                CpuAffinity::BootstrapCpu,
                2,
            )
            .unwrap();
        sched
            .enqueue(ThreadId(2), PriorityClass::High, CpuAffinity::Exact(1), 0)
            .unwrap();
        sched
            .enqueue(ThreadId(3), PriorityClass::Low, CpuAffinity::Any, 1)
            .unwrap();
        assert_eq!(sched.next_on(2), Ok(ScheduleDecision::run(ThreadId(3))));
        assert_eq!(sched.next_on(2), Ok(ScheduleDecision::idle()));
        assert_eq!(sched.next_on(0), Ok(ScheduleDecision::run(ThreadId(1))));
        assert_eq!(sched.next_on(1), Ok(ScheduleDecision::run(ThreadId(2))));
    }

    #[test]
    fn a_thief_rotates_across_victims_and_leaves_older_local_work() {
        let mut sched = scheduler(3);
        for (id, cpu) in [(1, 1), (2, 1), (3, 2), (4, 2)] {
            sched
                .enqueue(ThreadId(id), PriorityClass::Normal, CpuAffinity::Any, cpu)
                .unwrap();
        }
        assert_eq!(sched.next_on(0), Ok(ScheduleDecision::run(ThreadId(2))));
        assert_eq!(sched.next_on(0), Ok(ScheduleDecision::run(ThreadId(4))));
        assert_eq!(sched.next_on(1), Ok(ScheduleDecision::run(ThreadId(1))));
        assert_eq!(sched.next_on(2), Ok(ScheduleDecision::run(ThreadId(3))));
    }

    #[test]
    fn invalid_cpu_and_duplicate_enqueue_leave_queues_intact() {
        let mut sched = scheduler(2);
        let thread = ThreadId(1);
        assert_eq!(sched.next_on(2), Err(QueueError::UnknownCpu(2)));
        assert_eq!(
            sched.enqueue(thread, PriorityClass::Normal, CpuAffinity::Exact(2), 0),
            Err(QueueError::UnknownCpu(2)),
        );
        assert!(sched.is_empty());
        sched
            .enqueue(thread, PriorityClass::Normal, CpuAffinity::Any, 0)
            .unwrap();
        assert_eq!(
            sched.enqueue(thread, PriorityClass::High, CpuAffinity::Exact(1), 1),
            Err(QueueError::AlreadyQueued(thread)),
        );
        assert_eq!(sched.len(), 1);
        assert_eq!(sched.next_on(0), Ok(ScheduleDecision::run(thread)));
        sched
            .enqueue(thread, PriorityClass::High, CpuAffinity::Exact(1), 0)
            .unwrap();
        assert_eq!(sched.next_on(1), Ok(ScheduleDecision::run(thread)));
    }

    #[test]
    fn single_cpu_can_go_idle() {
        let mut sched = scheduler(1);
        assert_eq!(sched.next_on(0), Ok(ScheduleDecision::idle()));
    }
}
