//! Share immutable checksums, never the application's address space. The
//! boot CPU also checks blocks. Queued work has no reservation until the
//! callback actually starts, so a busy AP cannot delay the main thread.
use alloc::sync::{Arc, Weak};
use orbita_arch_x86_64::smp_ap;
use orbita_linux_abi::profile::{ReadVerification, Telegram, Verification};
use orbita_platform::log_line_fmt;
use spin::Mutex;

// Only one Telegram process may own the window. An old callback may
// help a new session, but cannot apply a result to a different snapshot.
// Dropping a cancelled session leaves no strong reference in this slot.
static CURRENT: Mutex<Weak<Verification>> = Mutex::new(Weak::new());

// The reader owns a bounded pool of complete immutable blocks. Each idle
// worker claims a block only once it starts running. The kernel never pins
// the volume or publishes a reference to the reader's growing Vec.
static READING: Mutex<Weak<ReadVerification>> = Mutex::new(Weak::new());

fn check_read() {
    let task = READING.lock().upgrade();
    if let Some(task) = task {
        task.check_one();
    }
}

pub(super) fn share(source: Weak<ReadVerification>) {
    *READING.lock() = source;
}

// This is a scheduling hint for the next transfer, never evidence of a
// claimed or completed block. The worker might already have returned.
pub(super) fn dispatch(pending: usize) -> bool {
    if pending == 0 {
        return false;
    }
    let mut remaining = pending;
    for id in 0..smp_ap::online_workers() as usize {
        if smp_ap::submit_if_idle(id, check_read) {
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
    remaining < pending
}

fn help() {
    // Drop the lock before hashing so other cores can work independently.
    let task = CURRENT.lock().upgrade();
    if let Some(task) = task {
        task.check_one();
    }
}

pub(super) struct Check {
    proof: Arc<Verification>,
    workers: usize,
    local: usize,
    total: usize,
}

impl Check {
    pub(super) fn start(source: &Telegram, early: usize, overlap_inline: Option<usize>) -> Option<Self> {
        let workers = smp_ap::online_workers() as usize;
        if workers == 0 || source.complete() {
            return None;
        }
        let proof = Arc::new(Verification::new(source));
        let total = proof.unclaimed() + early;
        #[cfg(feature = "test-kit")]
        if let Some(inline) = overlap_inline && early != 0 {
            if inline == 0 {
                log_line_fmt(format_args!(
                    "linux: Telegram read verification prefix={} blocks={}", early, total
                ));
            } else {
                log_line_fmt(format_args!(
                    "linux: Telegram read verification prefix={} blocks={} main={}", early, total, inline
                ));
            }
        }
        *CURRENT.lock() = Arc::downgrade(&proof);
        Some(Self {
            proof,
            workers,
            local: overlap_inline.unwrap_or(early),
            total,
        })
    }

    pub(super) fn percent(&self) -> u8 {
        self.proof.percent()
    }

    /// Enqueue at most one block on each idle AP. Never spin in the guest
    /// scheduler if the final block is already being checked on another CPU.
    pub(super) fn poll(&mut self) -> Result<(bool, Option<Telegram>), &'static str> {
        let available = self.proof.unclaimed().saturating_sub(1);
        for id in 0..self.workers.min(available) {
            smp_ap::submit_if_idle(id, help);
        }
        let advanced = self.proof.check_one();
        self.local += usize::from(advanced);
        let done = self.proof.finish()?;
        if cfg!(feature = "test-kit") && done.is_some() {
            log_line_fmt(format_args!(
                "linux: Telegram verification blocks={} main={} offloaded={} workers={}",
                self.total,
                self.local,
                self.total - self.local,
                self.workers
            ));
        }
        Ok((advanced, done))
    }
}
