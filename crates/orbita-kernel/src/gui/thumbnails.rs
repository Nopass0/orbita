//! One immutable file snapshot in flight for all desktop clients.
//! AP workers cannot reach the RAM volume, a window, or the system port.
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use orbita_arch_x86_64::smp_ap;
use orbita_ui::system::{ThumbnailRequest, ThumbnailTicket};
use spin::Mutex;

struct Ticket<T>(Arc<Mutex<Poll<Option<T>>>>);
impl<T> ThumbnailTicket<T> for Ticket<T> {
    fn poll(&mut self) -> Poll<Option<T>> {
        core::mem::replace(&mut *self.0.lock(), Poll::Pending)
    }
}

enum State {
    Idle,
    Queued(Box<dyn FnOnce() + Send>),
    Busy,
}
static WORK: Mutex<State> = Mutex::new(State::Idle);

// AP 0 drives presentation. The last AP also handles file snapshots,
// images and video. Offer a long script quantum only to a spare *idle*
// CPU between them. Never build a backlog in front of a rendering job.
static SCRIPT: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

fn interpret() {
    let job = SCRIPT.lock().take();
    if let Some(run) = job {
        run();
    }
}

pub(super) fn script(run: Box<dyn FnOnce() + Send>) -> Option<Box<dyn ThumbnailTicket<()>>> {
    let workers = smp_ap::online_workers() as usize;
    if workers < 3 || SCRIPT.lock().is_some() {
        return None;
    }
    // The GUI is the sole producer. A dropped ticket skips an unstarted
    // script. Neither execution nor deallocation holds the queue lock.
    let reply = Arc::new(Mutex::new(Poll::Pending));
    let weak = Arc::downgrade(&reply);
    *SCRIPT.lock() = Some(Box::new(move || {
        if weak.strong_count() != 0 {
            run();
            if let Some(slot) = weak.upgrade() {
                *slot.lock() = Poll::Ready(Some(()));
            }
        }
    }));
    if !smp_ap::submit_if_idle(workers - 2, interpret) {
        let unused = SCRIPT.lock().take();
        drop(unused);
        return None;
    }
    #[cfg(feature = "web-online-trace")]
    {
        use core::sync::atomic::{AtomicBool, Ordering};
        static REPORTED: AtomicBool = AtomicBool::new(false);
        if !REPORTED.swap(true, Ordering::Relaxed) {
            orbita_std::println!("Orbita OS: script offloaded to AP worker {}", workers - 2);
        }
    }
    Some(Box::new(Ticket(reply)))
}

fn decode() {
    let State::Queued(job) = core::mem::replace(&mut *WORK.lock(), State::Busy) else {
        return;
    };
    job();
    *WORK.lock() = State::Idle;
}

pub(super) fn schedule<T: Send + 'static, S: Send + 'static>(
    kind: &'static str,
    read: impl FnOnce() -> Option<S>,
    run: impl FnOnce(S) -> Option<T> + Send + 'static,
) -> ThumbnailRequest<T> {
    let workers = smp_ap::online_workers() as usize;
    if workers == 0 {
        return ThumbnailRequest::Ready(read().and_then(run));
    }
    // Only the BSP can enqueue. Drop the lock before touching the file.
    if !matches!(*WORK.lock(), State::Idle) {
        return ThumbnailRequest::Busy;
    }
    let Some(snapshot) = read() else {
        return ThumbnailRequest::Ready(None);
    };
    let reply = Arc::new(Mutex::new(Poll::Pending));
    let weak = Arc::downgrade(&reply);
    *WORK.lock() = State::Queued(Box::new(move || {
        if weak.strong_count() != 0 {
            let output = run(snapshot);
            if let Some(slot) = weak.upgrade() {
                *slot.lock() = Poll::Ready(output);
            }
        }
    }));
    if !smp_ap::submit_to(workers - 1, decode) {
        let unused = core::mem::replace(&mut *WORK.lock(), State::Idle);
        drop(unused);
        return ThumbnailRequest::Busy;
    }
    use core::sync::atomic::{AtomicU16, Ordering};
    static REPORTED: AtomicU16 = AtomicU16::new(0);
    let mask = match kind {
        "module" => 512,
        "java review" => 256,
        "compat" => 128,
        "java" => 64,
        "android" => 32,
        "account" => 16,
        "video" => 8,
        "web" => 4,
        "photo" => 2,
        _ => 1,
    };
    if REPORTED.fetch_or(mask, Ordering::Relaxed) & mask == 0 {
        orbita_std::println!("Orbita OS: {kind} offloaded to AP worker {}", workers - 1);
    }
    ThumbnailRequest::Pending(Box::new(Ticket(reply)))
}

/// An AP can reject submission after accepting the snapshot. Keep the
/// original allocation and decoder state in that case. Only the scheduled
/// worker or the caller receiving Busy can ever own the input.
pub(super) fn schedule_owned<T: Send + 'static, S: Send + 'static>(
    kind: &'static str,
    job: &mut Option<S>,
    run: impl FnOnce(S) -> Option<T> + Send + 'static,
) -> ThumbnailRequest<T> {
    let mut parked = None;
    let result = schedule(
        kind,
        || {
            let slot = Arc::new(Mutex::new(job.take()));
            parked = Some(slot.clone());
            Some(slot)
        },
        move |slot| {
            let work = slot.lock().take()?;
            run(work)
        },
    );
    if matches!(result, ThumbnailRequest::Busy)
        && let Some(slot) = parked
    {
        *job = slot.lock().take();
    }
    result
}
