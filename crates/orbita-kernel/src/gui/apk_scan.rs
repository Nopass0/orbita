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
    #[cfg(feature = "test-android-bootstrap")]
    admission: &'static str,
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

impl Job {
    fn offer(&mut self, scan: PreviewScan, primary: usize) -> Work {
        let (content, digest) = match scan.split() {
            Ok(parts) => parts,
            Err(scan) => {
                #[cfg(feature = "test-android-bootstrap")]
                {
                    self.admission = "source";
                }
                return Work::Single(scan);
            }
        };
        let job = FileJob {
            digest,
            #[cfg(feature = "test-android-bootstrap")]
            turns: 0,
        };
        // Only the primary AP calls this. Queue one bounded turn behind
        // a running renderer. Neither worker waits for the other one.
        let (result, _route) = FILE.start_helper(
            primary,
            job,
            |cpu| smp_ap::submit_if_idle(cpu, file_page),
            |cpu| smp_ap::submit_to(cpu, file_page),
        );
        #[cfg(feature = "test-android-bootstrap")]
        {
            self.admission = match _route {
                queue::Admission::Idle => "idle",
                queue::Admission::Queued => "queued",
                queue::Admission::Full => "full",
                queue::Admission::Occupied => "occupied",
            };
        }
        match result {
            Ok(ticket) => Work::Paired(content, ticket),
            Err(job) => content
                .join(job.digest)
                .map(Work::Single)
                .unwrap_or(Work::Failed),
        }
    }

    fn advance(&mut self) -> bool {
        if matches!(self.work, Work::Offer(..))
            && let Work::Offer(scan, primary) = core::mem::replace(&mut self.work, Work::Failed)
        {
            self.work = self.offer(scan, primary);
        }
        match &mut self.work {
            Work::Single(scan) => scan.advance(),
            Work::Paired(content, _) => content.advance(),
            Work::Offer(..) | Work::Failed => true,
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
            orbita_std::println!("APK split primary={} status={}", job.cpu, job.admission);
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
            job.advance()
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
        #[cfg(feature = "test-android-bootstrap")]
        admission: "single",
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
