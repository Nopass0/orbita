//! At most one owner can take the job. A failed AP handoff does not lose
//! the realm or snapshot. No lock is held while executing page work.
use super::{Problem, SystemPort};
use crate::system::{ThumbnailRequest, ThumbnailTicket};
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use spin::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Execution {
    Ui,
    Shared,
    Spare,
}

enum State<T> {
    Ready(Box<dyn FnOnce(Execution) -> T + Send>),
    Running,
    Done(T),
}

pub(super) struct Work<T> {
    slot: Arc<Mutex<State<T>>>,
    script: bool,
    pending: Option<Box<dyn ThumbnailTicket<()>>>,
}

impl<T: Send + 'static> Work<T> {
    pub fn new(run: impl FnOnce(bool) -> T + Send + 'static) -> Self {
        Self::make(false, move |mode| run(mode != Execution::Ui))
    }
    pub fn script(run: impl FnOnce(Execution) -> T + Send + 'static) -> Self {
        Self::make(true, run)
    }
    fn make(script: bool, run: impl FnOnce(Execution) -> T + Send + 'static) -> Self {
        Self {
            slot: Arc::new(Mutex::new(State::Ready(Box::new(run)))),
            script,
            pending: None,
        }
    }
    fn dispatch(&self) -> impl FnOnce(Execution) + Send + 'static {
        let slot = Arc::downgrade(&self.slot);
        move |mode| {
            let Some(slot) = slot.upgrade() else {
                return;
            };
            let state = core::mem::replace(&mut *slot.lock(), State::Running);
            let State::Ready(run) = state else {
                return;
            };
            let result = run(mode);
            *slot.lock() = State::Done(result);
        }
    }
    // Schedule immediately when the previous quantum returns. A host
    // without a spare CPU will do exactly one normal poll on the next tick.
    pub fn prefetch(&mut self, sys: &mut dyn SystemPort) {
        if self.script && self.pending.is_none() {
            let dispatch = self.dispatch();
            self.pending = sys.script_worker(Box::new(move || dispatch(Execution::Spare)));
        }
    }
    // A pulse may collect an already returned Waiting token only. Poll the
    // ordinary ticket afterwards, so a failed handoff is still terminal.
    #[cfg(feature = "test-v8-pulse")]
    pub(super) fn returned(&self, accept: impl FnOnce(&T) -> bool) -> bool {
        self.pending.is_some()
            && self.slot.try_lock().is_some_and(|state| match &*state {
                State::Done(output) => accept(output),
                _ => false,
            })
    }

    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Result<T, Problem>> {
        self.prefetch(sys);
        if let Some(ticket) = &mut self.pending {
            match ticket.poll() {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(Err(Problem::Cancelled)),
                Poll::Ready(Some(())) => self.pending = None,
            }
        } else {
            let dispatch = self.dispatch();
            let shared = Box::new(move |worker| {
                dispatch(if worker {
                    Execution::Shared
                } else {
                    Execution::Ui
                })
            });
            match sys.web_job(shared) {
                ThumbnailRequest::Ready(Some(())) => {}
                ThumbnailRequest::Ready(None) => return Poll::Ready(Err(Problem::Cancelled)),
                ThumbnailRequest::Busy => return Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    self.pending = Some(ticket);
                    return Poll::Pending;
                }
            }
        }
        let state = core::mem::replace(&mut *self.slot.lock(), State::Running);
        Poll::Ready(match state {
            State::Done(result) => Ok(result),
            _ => Err(Problem::Cancelled),
        })
    }
}

#[cfg(all(test, feature = "test-v8-pulse"))]
mod pulse_tests {
    use super::*;
    use crate::system::NullSystem;

    struct Ticket(bool);
    impl ThumbnailTicket<()> for Ticket {
        fn poll(&mut self) -> Poll<Option<()>> {
            Poll::Ready(self.0.then_some(()))
        }
    }

    #[test]
    fn a_completed_result_is_still_owned_by_the_returning_ticket() {
        for success in [false, true] {
            let mut work = Work::script(|_| 42);
            assert!(!work.returned(|_| true));
            let run = work.dispatch();
            work.pending = Some(Box::new(Ticket(success)));
            assert!(!work.returned(|_| true));
            run(Execution::Shared);
            assert!(!work.returned(|n| *n != 42));
            assert!(work.returned(|n| *n == 42));
            let reply = work.poll(&mut NullSystem);
            if success {
                assert!(matches!(reply, Poll::Ready(Ok(42))));
            } else {
                assert!(matches!(reply, Poll::Ready(Err(Problem::Cancelled))));
            }
        }
    }
}
