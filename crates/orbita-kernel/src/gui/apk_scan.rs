//! One revocable APK check, separate from AP #0 presentation. Each turn
//! reads one 64 KiB page and yields to any queued rendering helpers.
mod queue;

use alloc::boxed::Box;
use core::task::Poll;
use orbita_apk::{Error, Preview, PreviewScan};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::system::{ThumbnailRequest, ThumbnailTicket};

struct Job {
    scan: PreviewScan,
    #[cfg(feature = "test-android-bootstrap")]
    turns: usize,
    #[cfg(feature = "test-android-bootstrap")]
    cpu: usize,
}

static CHECK: queue::Queue<Job> = queue::Queue::new();

struct Ticket(queue::Ticket<Job>);
impl ThumbnailTicket<PreviewScan> for Ticket {
    fn poll(&mut self) -> Poll<Option<PreviewScan>> {
        self.0.poll().map(|job| {
            #[cfg(feature = "test-android-bootstrap")]
            orbita_std::println!(
                "APK v2 scan worker={} page=65536 turns={}",
                job.cpu,
                job.turns
            );
            Some(job.scan)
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
            job.scan.advance()
        },
        |cpu| smp_ap::submit_to(cpu, check),
    );
}

pub(super) fn submit(card: &mut Preview) -> Result<ThumbnailRequest<PreviewScan>, Error> {
    let workers = smp_ap::online_workers() as usize;
    let Some(_cpu) = queue::Queue::<Job>::worker(workers) else {
        return Ok(ThumbnailRequest::Ready(None));
    };
    let Some(scan) = card.take_scan() else {
        return Ok(ThumbnailRequest::Ready(None));
    };
    let job = Job {
        scan,
        #[cfg(feature = "test-android-bootstrap")]
        turns: 0,
        #[cfg(feature = "test-android-bootstrap")]
        cpu: _cpu,
    };
    match CHECK.start(workers, job, |cpu| smp_ap::submit_to(cpu, check)) {
        Ok(ticket) => Ok(ThumbnailRequest::Pending(Box::new(Ticket(ticket)))),
        Err(job) => {
            job.scan.restore(card)?;
            Ok(ThumbnailRequest::Busy)
        }
    }
}
