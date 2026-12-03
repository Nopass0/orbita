//! Priority-aware round-robin scheduler.

use crate::contract::{ScheduleDecision, Scheduler};
use crate::priority::PriorityClass;
use crate::runqueue::ReadyQueue;
use orbita_threading::ThreadId;

/// Simple scheduler that round-robins within each priority class.
///
/// The scheduler always prefers higher priority queues and rotates items
/// within the selected queue to keep the policy fair.
pub struct RoundRobinScheduler {
    ready: ReadyQueue<ThreadId>,
}

impl RoundRobinScheduler {
    /// Create an empty scheduler.
    pub fn new() -> Self {
        Self {
            ready: ReadyQueue::new(),
        }
    }
}

impl Default for RoundRobinScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for RoundRobinScheduler {
    fn enqueue(&mut self, thread: ThreadId, priority: PriorityClass) {
        self.ready.push(thread, priority);
    }

    fn next(&mut self) -> ScheduleDecision {
        self.ready
            .pop()
            .map_or_else(ScheduleDecision::idle, ScheduleDecision::run)
    }

    fn len(&self) -> usize {
        self.ready.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_policy_drains_all_priorities_and_preserves_fifo() {
        let mut scheduler = RoundRobinScheduler::new();
        for (id, priority) in [
            (1, PriorityClass::Idle),
            (2, PriorityClass::Normal),
            (3, PriorityClass::Low),
            (4, PriorityClass::Realtime),
            (5, PriorityClass::High),
            (6, PriorityClass::Normal),
        ] {
            scheduler.enqueue(ThreadId(id), priority);
        }
        assert_eq!(scheduler.len(), 6);
        for id in [4, 5, 2, 6, 3, 1] {
            assert_eq!(scheduler.next(), ScheduleDecision::run(ThreadId(id)));
        }
        assert!(scheduler.is_empty());
        assert_eq!(scheduler.next(), ScheduleDecision::idle());
    }
}
