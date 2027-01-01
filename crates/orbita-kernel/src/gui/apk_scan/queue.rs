//! One bounded read per turn. Never hold a queue or reply lock over I/O.
//! The GUI owns the primary ticket. Its value may own a helper ticket.
//! Running workers discard their value if the owner dropped the ticket.
use alloc::sync::{Arc, Weak};
use core::task::Poll;
use spin::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Admission {
    Idle,
    Queued,
    Full,
    Occupied,
}

struct Slot<T> {
    value: Option<T>,
    ready: bool,
}
type Address<T> = Weak<Mutex<Slot<T>>>;
pub(super) struct Ticket<T>(Arc<Mutex<Slot<T>>>);
pub(super) struct Queue<T>(Mutex<Option<(usize, Address<T>)>>);

impl<T> Ticket<T> {
    pub(super) fn poll(&self) -> Poll<T> {
        let Some(mut state) = self.0.try_lock() else {
            return Poll::Pending;
        };
        if state.ready
            && let Some(value) = state.value.take()
        {
            Poll::Ready(value)
        } else {
            Poll::Pending
        }
    }
}

impl<T> Queue<T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    // AP #0 owns presentation. Two CPUs total are the BSP and AP #0.
    pub(super) fn worker(workers: usize) -> Option<usize> {
        workers.checked_sub(1).filter(|&cpu| cpu != 0)
    }

    fn offer(&self, cpu: usize, address: Address<T>, submit: impl FnOnce(usize) -> bool) -> bool {
        let Some(mut queued) = self.0.try_lock() else {
            return false;
        };
        if queued.is_some() {
            return false;
        }
        *queued = Some((cpu, address));
        if submit(cpu) {
            return true;
        }
        *queued = None;
        false
    }

    // The secondary check is mandatory even if a renderer is already
    // running. Offer exactly one page to the same CPU at the back of its
    // queue. A rejected offer restores the original, untouched digest.
    pub(super) fn start_helper(
        &self,
        primary: usize,
        value: T,
        idle: impl FnOnce(usize) -> bool,
        enqueue: impl FnOnce(usize) -> bool,
    ) -> (Result<Ticket<T>, T>, Admission) {
        let mut route = Admission::Occupied;
        let result = self.start(primary, value, |cpu| {
            route = if idle(cpu) {
                Admission::Idle
            } else if enqueue(cpu) {
                Admission::Queued
            } else {
                Admission::Full
            };
            route != Admission::Full
        });
        (result, route)
    }

    pub(super) fn start(
        &self,
        workers: usize,
        value: T,
        submit: impl FnOnce(usize) -> bool,
    ) -> Result<Ticket<T>, T> {
        let Some(cpu) = Self::worker(workers) else {
            return Err(value);
        };
        let reply = Arc::new(Mutex::new(Slot {
            value: None,
            ready: false,
        }));
        let mut state = reply.lock();
        if !self.offer(cpu, Arc::downgrade(&reply), submit) {
            return Err(value);
        }
        state.value = Some(value);
        drop(state);
        Ok(Ticket(reply))
    }

    pub(super) fn step(
        &self,
        run: impl FnOnce(&mut T) -> bool,
        submit: impl FnOnce(usize) -> bool,
    ) {
        let Some((cpu, address)) = self.0.lock().take() else {
            return;
        };
        let mut value = {
            let Some(reply) = address.upgrade() else {
                return;
            };
            let Some(value) = reply.lock().value.take() else {
                return;
            };
            value
        };
        let done = run(&mut value);
        let Some(reply) = address.upgrade() else {
            return;
        };
        reply.lock().value = Some(value);
        // Go to the back of the queue after each page. A full queue
        // returns the same partially checked work to the card.
        if done || !self.offer(cpu, address, submit) {
            reply.lock().ready = true;
        }
    }
}

#[cfg(test)]
#[test]
fn a_publishing_worker_never_holds_up_the_gui() {
    let queue = Queue::new();
    let ticket = queue.start(2, (), |_| true).unwrap();
    let _publishing = ticket.0.lock();
    assert!(ticket.poll().is_pending());
    let _dequeue = queue.0.lock();
    assert!(queue.start(2, (), |_| panic!("contended")).is_err());
}
