//! One immutable file snapshot in flight for all desktop clients.
//! AP workers cannot reach the RAM volume, a window, or the system port.
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use orbita_arch_x86_64::smp_ap;
use orbita_ui::system::{ThumbnailRequest, ThumbnailTicket};
use spin::Mutex;

struct Ticket<T, L> {
    reply: Arc<Mutex<Poll<Option<T>>>>,
    // An owned job keeps the queued input here until the worker takes
    // it or the ticket is dropped. Script and snapshot jobs use ().
    _input: L,
}

impl<T, L> ThumbnailTicket<T> for Ticket<T, L> {
    fn poll(&mut self) -> Poll<Option<T>> {
        core::mem::replace(&mut *self.reply.lock(), Poll::Pending)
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
    Some(Box::new(Ticket { reply, _input: () }))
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
    dispatch(
        kind,
        true,
        || read().map(|input| (input, ())),
        move |input, _| run(input),
    )
}

fn dispatch<T: Send + 'static, S: Send + 'static, L: 'static>(
    kind: &'static str,
    allow_inline: bool,
    read: impl FnOnce() -> Option<(S, L)>,
    run: impl FnOnce(S, &dyn Fn() -> bool) -> Option<T> + Send + 'static,
) -> ThumbnailRequest<T> {
    let workers = smp_ap::online_workers() as usize;
    if workers == 0 {
        if !allow_inline {
            return ThumbnailRequest::Busy;
        }
        return ThumbnailRequest::Ready(read().and_then(|(input, _lease)| run(input, &|| false)));
    }
    // Only the BSP can enqueue. Drop the lock before touching the file.
    if !matches!(*WORK.lock(), State::Idle) {
        return ThumbnailRequest::Busy;
    }
    let Some((snapshot, lease)) = read() else {
        return ThumbnailRequest::Ready(None);
    };
    let reply = Arc::new(Mutex::new(Poll::Pending));
    let weak = Arc::downgrade(&reply);
    *WORK.lock() = State::Queued(Box::new(move || {
        if weak.strong_count() != 0 {
            // Never upgrade the weak reference across a read. Otherwise
            // dropping the GUI ticket could not cancel an in-flight job.
            let output = run(snapshot, &|| weak.strong_count() == 0);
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
    ThumbnailRequest::Pending(Box::new(Ticket {
        reply,
        _input: lease,
    }))
}

/// An AP can reject submission after accepting the snapshot. Keep the
/// original allocation and decoder state in that case. Only the scheduled
/// worker or the caller receiving Busy can ever own the input.
pub(super) fn schedule_owned<T: Send + 'static, S: Send + 'static>(
    kind: &'static str,
    job: &mut Option<S>,
    run: impl FnOnce(S) -> Option<T> + Send + 'static,
) -> ThumbnailRequest<T> {
    schedule_revocable(kind, job, true, move |input, _| run(input))
}

/// A rejected offer restores the same input. A pending ticket owns the
/// cancellation signal, including during an outstanding file read.
pub(super) fn schedule_revocable<T: Send + 'static, S: Send + 'static>(
    kind: &'static str,
    job: &mut Option<S>,
    allow_inline: bool,
    run: impl FnOnce(S, &dyn Fn() -> bool) -> Option<T> + Send + 'static,
) -> ThumbnailRequest<T> {
    let mut parked = None;
    let result = dispatch(
        kind,
        allow_inline,
        || {
            let slot = Arc::new(Mutex::new(job.take()));
            let address = Arc::downgrade(&slot);
            parked = Some(slot.clone());
            Some((address, slot))
        },
        move |address, cancelled| {
            let work = address.upgrade()?.lock().take()?;
            run(work, cancelled)
        },
    );
    if matches!(result, ThumbnailRequest::Busy)
        && let Some(slot) = parked
    {
        *job = slot.lock().take();
    }
    result
}
