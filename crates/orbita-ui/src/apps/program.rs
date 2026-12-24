//! One explicitly requested interpreter invocation. Only immutable bytes
//! and literal arguments leave the GUI thread. Dropping the originating
//! tab or closing the review window cancels the queued or running job.
use crate::system::{SystemPort, ThumbnailRequest, ThumbnailTicket};
use alloc::boxed::Box;
use core::task::Poll;

pub(super) trait Program {
    type Output;
    type Error;
    const TIMEOUT: Self::Error;
    const FAILED: Self::Error;
    fn schedule(
        &self,
        sys: &mut dyn SystemPort,
    ) -> ThumbnailRequest<Result<Self::Output, Self::Error>>;
    fn cancel(&self);
}

impl Program for orbita_jvm::Task {
    type Output = orbita_jvm::Output;
    type Error = orbita_jvm::Error;
    const TIMEOUT: Self::Error = Self::Error::Budget;
    const FAILED: Self::Error = Self::Error::State;
    fn schedule(
        &self,
        sys: &mut dyn SystemPort,
    ) -> ThumbnailRequest<Result<Self::Output, Self::Error>> {
        sys.java_run(self.clone())
    }
    fn cancel(&self) {
        self.cancellation().cancel()
    }
}

impl Program for orbita_compat::Task {
    type Output = orbita_compat::Output;
    type Error = orbita_compat::Error;
    const TIMEOUT: Self::Error = Self::Error::Budget;
    const FAILED: Self::Error = Self::Error::Cancelled;
    fn schedule(
        &self,
        sys: &mut dyn SystemPort,
    ) -> ThumbnailRequest<Result<Self::Output, Self::Error>> {
        sys.compat_run(self.clone())
    }
    fn cancel(&self) {
        self.cancellation().cancel()
    }
}

type Reply<T> = Result<<T as Program>::Output, <T as Program>::Error>;
pub(super) struct Execution<T: Program> {
    task: T,
    ticket: Option<Box<dyn ThumbnailTicket<Reply<T>>>>,
    since: Option<f64>,
    finished: bool,
}

impl<T: Program> Drop for Execution<T> {
    fn drop(&mut self) {
        // A completed review shares its immutable input and cancellation
        // token with a subsequent explicit invocation.
        if !self.finished {
            self.task.cancel()
        }
    }
}

impl<T: Program> Execution<T> {
    pub fn new(task: T) -> Self {
        Self {
            task,
            ticket: None,
            since: None,
            finished: false,
        }
    }
    pub fn poll(&mut self, sys: &mut dyn SystemPort, now: f64) -> Poll<Reply<T>> {
        if self.finished {
            return Poll::Ready(Err(T::FAILED));
        }
        let since = *self.since.get_or_insert(now);
        if now < since || now - since > 45. {
            self.finished = true;
            self.task.cancel();
            return Poll::Ready(Err(T::TIMEOUT));
        }
        let reply = if let Some(ticket) = &mut self.ticket {
            ticket.poll()
        } else {
            match self.task.schedule(sys) {
                ThumbnailRequest::Busy => Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    self.ticket = Some(ticket);
                    Poll::Pending
                }
                ThumbnailRequest::Ready(out) => Poll::Ready(out),
            }
        };
        reply.map(|v| {
            self.finished = true;
            v.unwrap_or(Err(T::FAILED))
        })
    }
}
