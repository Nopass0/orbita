//! Optional measurement of the current active desktop only. Reuse LOCAL's
//! existing lock and trap timestamps. No new lock or clock read per reply.
mod stats;
use super::{LOCAL, LocalCalls, kernel, library_root};
use core::fmt;
use stats::Collector;
pub(in crate::abi) use stats::Totals;

pub(super) struct Slot {
    pub(super) batch: Option<(LocalCalls, u64)>,
    observer: Option<Collector>,
}

impl Slot {
    pub(super) const fn new() -> Self {
        Self {
            batch: None,
            observer: None,
        }
    }

    pub(super) fn reply(&mut self, owner: u64, number: u64, direct: bool, trap: u64, end: u64) {
        if let Some(observer) = self.observer.as_mut() {
            observer.reply(owner, number, direct, trap, end);
        }
    }

    pub(super) fn stopped(
        &mut self,
        owner: u64,
        start: u64,
        stop: u64,
        end: u64,
    ) -> (kernel::LocalReplies, u64) {
        let (completed, ticks) = self
            .batch
            .take()
            .map_or((kernel::LocalReplies::default(), 0), |(batch, ticks)| {
                (batch.snapshot(), ticks)
            });
        if let Some(observer) = self.observer.as_mut() {
            observer.stopped(
                owner,
                [start, stop, end],
                LocalCalls::count(completed),
                ticks,
            );
        }
        (completed, ticks)
    }
}

/// The turn never carries the lock into the guest. A nested attempt cannot
/// replace the original observer. On cancellation no sample is published.
pub(in crate::abi) struct Turn {
    root: u64,
}

impl Turn {
    pub(in crate::abi) fn begin() -> Option<Self> {
        let root = library_root()?;
        let mut slot = LOCAL.lock();
        if slot.batch.is_some() || slot.observer.is_some() {
            return None;
        }
        slot.observer = Some(Collector::new(root));
        Some(Self { root })
    }

    pub(in crate::abi) fn finish(self) -> Option<Totals> {
        let owner = library_root();
        let mut slot = LOCAL.lock();
        if owner != Some(self.root) || slot.batch.is_some() {
            return None;
        }
        let observer = slot.observer.take()?;
        observer.finish()
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut slot = LOCAL.lock();
        if slot.observer.as_ref().is_some_and(|o| o.root == self.root) {
            slot.observer = None;
        }
    }
}

impl fmt::Display for Totals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::gui::tsc_ns;
        let enabled = u8::from(cfg!(feature = "desktop-local-frame"));
        write!(
            f,
            "mode={enabled} turns={} entries={} clocks={} identities={} direct={}",
            self.turns, self.entries, self.clocks, self.identities, self.direct
        )?;
        write!(
            f,
            " clock_ns={} identity_ns={} entry_ns={} trap_ns={}",
            tsc_ns(self.clock_ticks),
            tsc_ns(self.id_ticks),
            tsc_ns(self.entry_ticks),
            tsc_ns(self.trap_ticks)
        )
    }
}
