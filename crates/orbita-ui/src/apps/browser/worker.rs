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
