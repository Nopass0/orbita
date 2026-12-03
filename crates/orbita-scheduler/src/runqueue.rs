//! Shared priority queues for local dispatch and work stealing.

use alloc::collections::VecDeque;

use crate::PriorityClass;

pub(crate) struct ReadyQueue<T> {
    queues: [VecDeque<T>; 5],
}

impl<T> ReadyQueue<T> {
    pub(crate) fn new() -> Self {
        Self {
            queues: core::array::from_fn(|_| VecDeque::new()),
        }
    }

    pub(crate) fn push(&mut self, item: T, priority: PriorityClass) {
        self.queues[usize::from(priority.rank())].push_back(item);
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        self.queues.iter_mut().find_map(VecDeque::pop_front)
    }

    pub(crate) fn steal(&mut self, can_move: impl Fn(&T) -> bool) -> Option<T> {
        self.queues.iter_mut().find_map(|queue| {
            let index = queue.iter().rposition(&can_move)?;
            queue.remove(index)
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.queues.iter().map(VecDeque::len).sum()
    }
}
