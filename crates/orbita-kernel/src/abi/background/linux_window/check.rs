//! Share immutable checksums, never the application's address space. The
//! boot CPU also checks blocks. Queued work has no reservation until the
//! callback actually starts, so a busy AP cannot delay the main thread.
use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_arch_x86_64::smp_ap;
use orbita_linux_abi::profile::{IdlePrefix, Telegram, Verification};
use orbita_platform::log_line_fmt;
use spin::Mutex;

// Only one Telegram process may own the window. An old callback may
// help a new session, but cannot apply a result to a different snapshot.
// Dropping a cancelled session leaves no strong reference in this slot.
static CURRENT: Mutex<Weak<Verification>> = Mutex::new(Weak::new());

fn help() {
    // Drop the lock before hashing so other cores can work independently.
    let task = CURRENT.lock().upgrade();
    if let Some(task) = task {
        // This guard is atomic with the claim. Even an idle callback
        // racing the first foreground poll leaves one block to the BSP.
        task.check_spare();
    }
}

// The normal GUI pacer is the only producer. A package that is absent,
// launched or fully prefetched costs one acquire load in a quiet turn.
// An AP sees only a shared snapshot, not the GUI, disk or user address space.
enum Idle {
    Pending(Telegram),
    Serial(IdlePrefix),
    Parallel(Check),
}
static IDLE: Mutex<Option<Idle>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);

pub(super) fn prime(source: &Telegram) {
    // The boot volume is pinned before AP bring-up. Choose the worker
    // set on the first quiet GUI turn, when online_workers is meaningful.
    *IDLE.lock() = Some(Idle::Pending(source.clone()));
    ENABLED.store(true, Ordering::Release);
}

/// No busy wait. On one CPU bound a poll to 8 KiB. Otherwise keep at
/// least half of the APs available for rendering (except on a dual core).
pub(super) fn idle() {
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    let mut slot = IDLE.lock();
    if let Some(Idle::Pending(source)) = slot.as_ref() {
        *slot = Some(match Check::new(source) {
            Some(check) => Idle::Parallel(check),
            None => Idle::Serial(IdlePrefix::new(source)),
        });
    }
    let more = match slot.as_mut() {
        Some(Idle::Serial(prefix)) => prefix.advance(),
        Some(Idle::Parallel(check)) if check.proof.has_spare() => {
            let count = (check.workers / 2).max(1);
            // Use a fixed subset even across overlapping idle turns.
            // If these APs are busy, leave the other workers to the GUI.
            for id in check.workers - count..check.workers {
                smp_ap::submit_if_idle(id, help);
            }
            true
        }
        _ => false,
    };
    if !more {
        ENABLED.store(false, Ordering::Release);
    }
}

pub(super) struct Check {
    proof: Arc<Verification>,
    workers: usize,
    local: usize,
    total: usize,
}

impl Check {
    pub(super) fn start(source: &mut Telegram) -> Option<Self> {
        ENABLED.store(false, Ordering::Release);
        let pending = IDLE.lock().take();
        match pending {
            Some(Idle::Serial(prefix)) => {
                let ready = prefix.transfer(source);
                if cfg!(feature = "test-kit") && ready != 0 {
                    log_line_fmt(format_args!(
                        "linux: Telegram idle blocks={ready} mode=single"
                    ));
                }
            }
            Some(Idle::Parallel(check)) if check.proof.matches(source) => {
                if cfg!(feature = "test-kit") {
                    let started = check.total - check.proof.unclaimed();
                    log_line_fmt(format_args!(
                        "linux: Telegram idle claimed={started} mode=parallel"
                    ));
                }
                return Some(check);
            }
            _ => {}
        }
        Self::new(source)
    }

    fn new(source: &Telegram) -> Option<Self> {
        let workers = smp_ap::online_workers() as usize;
        if workers == 0 || source.complete() {
            return None;
        }
        let proof = Arc::new(Verification::new(source));
        let total = proof.unclaimed();
        *CURRENT.lock() = Arc::downgrade(&proof);
        Some(Self {
            proof,
            workers,
            local: 0,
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
