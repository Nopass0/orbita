//! One revocable APK check, separate from AP #0 presentation. Each turn
//! reads one 64 KiB page and yields to any queued rendering helpers.
mod queue;

use alloc::boxed::Box;
use core::task::{Poll, ready};
use orbita_apk::{Error, Preview, PreviewContent, PreviewDigest, PreviewScan};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::system::{ThumbnailRequest, ThumbnailTicket};

enum Work {
    Single(PreviewScan),
    Offer(PreviewScan, usize),
    Paired(PreviewContent, queue::Ticket<FileJob>),
    Failed,
}

struct Job {
    work: Work,
    #[cfg(feature = "test-android-bootstrap")]
    turns: usize,
    #[cfg(feature = "test-android-bootstrap")]
    cpu: usize,
}

struct FileJob {
    digest: PreviewDigest,
    #[cfg(feature = "test-android-bootstrap")]
    turns: usize,
}

static CHECK: queue::Queue<Job> = queue::Queue::new();
static FILE: queue::Queue<FileJob> = queue::Queue::new();

fn file_page() {
    FILE.step(
        |job| {
            #[cfg(feature = "test-android-bootstrap")]
            {
                job.turns += 1;
            }
            job.digest.advance()
        },
        |cpu| smp_ap::submit_to(cpu, file_page),
    );
}

impl Work {
    fn offer(scan: PreviewScan, primary: usize) -> Self {
        let (content, digest) = match scan.split() {
            Ok(parts) => parts,
            Err(scan) => return Self::Single(scan),
        };
        let job = FileJob {
            digest,
            #[cfg(feature = "test-android-bootstrap")]
            turns: 0,
        };
        // Exclude the primary worker. Queue::worker also excludes AP #0.
        // If the spare AP is in use, restore the untouched serial check.
        match FILE.start(primary, job, |cpu| smp_ap::submit_if_idle(cpu, file_page)) {
            Ok(ticket) => Self::Paired(content, ticket),
            Err(job) => content
                .join(job.digest)
                .map(Self::Single)
                .unwrap_or(Self::Failed),
        }
    }

    fn advance(&mut self) -> bool {
        if matches!(self, Self::Offer(..))
            && let Self::Offer(scan, primary) = core::mem::replace(self, Self::Failed)
        {
            *self = Self::offer(scan, primary);
        }
        match self {
            Self::Single(scan) => scan.advance(),
            Self::Paired(content, _) => content.advance(),
            Self::Offer(..) | Self::Failed => true,
        }
    }
}

struct Ticket {
    queue: queue::Ticket<Job>,
    pending: Option<Job>,
}

impl ThumbnailTicket<PreviewScan> for Ticket {
    fn poll(&mut self) -> Poll<Option<PreviewScan>> {
        let job = match self.pending.take() {
            Some(job) => job,
            None => ready!(self.queue.poll()),
        };
        // Poll without waiting on either AP. A queue may return a partial
        // check. Both cursors survive so the next turn never rehashes data.
        let file = if let Work::Paired(_, other) = &job.work {
            let Poll::Ready(file) = other.poll() else {
                self.pending = Some(job);
                return Poll::Pending;
            };
            Some(file)
        } else {
            None
        };
        #[cfg(feature = "test-android-bootstrap")]
        {
            orbita_std::println!(
                "APK v2 scan worker={} page=65536 turns={}",
                job.cpu,
                job.turns
            );
            if let Some(file) = &file {
                orbita_std::println!(
                    "APK v2 digest worker={} page=65536 turns={}",
                    job.cpu - 1,
                    file.turns
                );
            }
        }
        Poll::Ready(match job.work {
            Work::Single(scan) => Some(scan),
            Work::Paired(content, _) => file.and_then(|f| content.join(f.digest).ok()),
            Work::Offer(..) | Work::Failed => None,
        })
    }
}

fn check() {
    CHECK.step(
        |job| {
            #[cfg(feature = "test-android-bootstrap")]
            {
                job.turns += 1;
            }
            job.work.advance()
        },
        |cpu| smp_ap::submit_to(cpu, check),
    );
}

pub(super) fn submit(card: &mut Preview) -> Result<ThumbnailRequest<PreviewScan>, Error> {
    let workers = smp_ap::online_workers() as usize;
    let Some(cpu) = queue::Queue::<Job>::worker(workers) else {
        return Ok(ThumbnailRequest::Ready(None));
    };
    let Some(scan) = card.take_scan() else {
        return Ok(ThumbnailRequest::Ready(None));
    };
    let work = if cpu > 1 && card.size() > orbita_apk::MAX_APK {
        Work::Offer(scan, cpu)
    } else {
        Work::Single(scan)
    };
    let job = Job {
        work,
        #[cfg(feature = "test-android-bootstrap")]
        turns: 0,
        #[cfg(feature = "test-android-bootstrap")]
        cpu,
    };
    match CHECK.start(workers, job, |cpu| smp_ap::submit_to(cpu, check)) {
        Ok(queue) => Ok(ThumbnailRequest::Pending(Box::new(Ticket {
            queue,
            pending: None,
        }))),
        Err(job) => {
            let (Work::Single(scan) | Work::Offer(scan, _)) = job.work else {
                return Err(Error::Changed);
            };
            scan.restore(card)?;
            Ok(ThumbnailRequest::Busy)
        }
    }
}
