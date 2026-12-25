//! At most one owner can take the job. A failed AP handoff does not lose
//! the realm or snapshot. No lock is held while executing page work.
use super::{Problem, SystemPort};
use crate::system::{ThumbnailRequest, ThumbnailTicket};
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use spin::Mutex;

enum State<T> {
    Ready(Box<dyn FnOnce(bool) -> T + Send>),
    Running,
    Done(T),
}

pub(super) struct Work<T> {
    slot: Arc<Mutex<State<T>>>,
    pending: Option<Box<dyn ThumbnailTicket<()>>>,
}

impl<T: Send + 'static> Work<T> {
    pub fn new(run: impl FnOnce(bool) -> T + Send + 'static) -> Self {
        Self {
            slot: Arc::new(Mutex::new(State::Ready(Box::new(run)))),
            pending: None,
        }
    }
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Result<T, Problem>> {
        if let Some(ticket) = &mut self.pending {
            match ticket.poll() {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(Err(Problem::Cancelled)),
                Poll::Ready(Some(())) => self.pending = None,
            }
        } else {
            let slot = Arc::downgrade(&self.slot);
            let dispatch = Box::new(move |worker| {
                let Some(slot) = slot.upgrade() else {
                    return;
                };
                let state = core::mem::replace(&mut *slot.lock(), State::Running);
                let State::Ready(run) = state else {
                    return;
                };
                let result = run(worker);
                *slot.lock() = State::Done(result);
            });
            match sys.web_job(dispatch) {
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
