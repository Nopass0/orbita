//! At most one immutable file snapshot in flight for all desktop clients.
//! Workers cannot reach the RAM volume, a window, or the system port.
use alloc::{
    boxed::Box,
    sync::{Arc, Weak},
    vec::Vec,
};
use core::task::Poll;
use orbita_arch_x86_64::smp_ap;
use orbita_ui::system::{Thumbnail, ThumbnailRequest, ThumbnailTicket, decode_thumbnail};
use spin::Mutex;

type ResultSlot = Mutex<Poll<Option<Thumbnail>>>;
struct Ticket(Arc<ResultSlot>);
impl ThumbnailTicket for Ticket {
    fn poll(&mut self) -> Poll<Option<Thumbnail>> {
        core::mem::replace(&mut *self.0.lock(), Poll::Pending)
    }
}
struct Work {
    bytes: Vec<u8>,
    reply: Weak<ResultSlot>,
}
enum State {
    Idle,
    Queued(Work),
    Busy,
}
static WORK: Mutex<State> = Mutex::new(State::Idle);

fn decode() {
    let State::Queued(job) = core::mem::replace(&mut *WORK.lock(), State::Busy) else {
        return;
    };
    if job.reply.strong_count() != 0 {
        let image = decode_thumbnail(&job.bytes);
        if let Some(reply) = job.reply.upgrade() {
            *reply.lock() = Poll::Ready(image);
        }
    }
    *WORK.lock() = State::Idle;
}

pub(super) fn schedule(read: impl FnOnce() -> Option<Vec<u8>>) -> ThumbnailRequest {
    let workers = smp_ap::online_workers() as usize;
    if workers == 0 {
        return ThumbnailRequest::Ready(read().as_deref().and_then(decode_thumbnail));
    }
    // There is a single producer (the BSP). Do not hold the lock over a
    // filesystem read, a decoder, a queue submission or a dropped snapshot.
    if !matches!(*WORK.lock(), State::Idle) {
        return ThumbnailRequest::Busy;
    }
    let Some(bytes) = read() else {
        return ThumbnailRequest::Ready(None);
    };
    let reply = Arc::new(Mutex::new(Poll::Pending));
    *WORK.lock() = State::Queued(Work {
        bytes,
        reply: Arc::downgrade(&reply),
    });
    if !smp_ap::submit_to(workers - 1, decode) {
        *WORK.lock() = State::Idle;
        return ThumbnailRequest::Busy;
    }
    static REPORTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if !REPORTED.swap(true, core::sync::atomic::Ordering::Relaxed) {
        orbita_std::println!(
            "Orbita OS: thumbnail offloaded to AP worker {}",
            workers - 1
        );
    }
    ThumbnailRequest::Pending(Box::new(Ticket(reply)))
}
