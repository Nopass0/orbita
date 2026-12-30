//! Collect bounded aggregate timing for the paired USB experiment.
//! Only the dedicated diagnostic image supplies a clock.
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The four fields describe completed reads of one selected source.
/// They never contain page addresses, digests or transfer contents.
pub struct Meter {
    clock: fn() -> u64,
    counts: [AtomicU64; 4],
    retained: [AtomicU64; 5],
}

impl Meter {
    /// Use one monotonic microsecond clock for both intervals.
    pub const fn new(clock: fn() -> u64) -> Self {
        Self {
            clock,
            counts: [const { AtomicU64::new(0) }; 4],
            retained: [const { AtomicU64::new(0) }; 5],
        }
    }

    /// The serial benchmark has stopped the participant between samples.
    /// Return batches, bytes, device microseconds and digest microseconds.
    pub fn drain(&self) -> [u64; 4] {
        core::array::from_fn(|i| self.counts[i].swap(0, Relaxed))
    }

    /// Bytes served, stored, refused for lack of headroom, released under
    /// pressure and expired. Count from the previous accepted window (or
    /// boot), not the next launch: the collector can run between owners.
    pub fn drain_retained(&self) -> [u64; 5] {
        core::array::from_fn(|i| self.retained[i].swap(0, Relaxed))
    }

    pub(super) fn served(&self, bytes: usize) {
        self.retained[0].fetch_add(bytes as u64, Relaxed);
    }

    pub(super) fn stored(&self, bytes: usize) {
        self.retained[1].fetch_add(bytes as u64, Relaxed);
    }

    pub(super) fn refused(&self, bytes: usize) {
        self.retained[2].fetch_add(bytes as u64, Relaxed);
    }

    pub(super) fn released(&self, bytes: usize, pressure: bool) {
        self.retained[if pressure { 3 } else { 4 }].fetch_add(bytes as u64, Relaxed);
    }

    pub(super) fn now(&self) -> u64 {
        (self.clock)()
    }

    pub(super) fn record(&self, bytes: usize, before: u64, loaded: u64) {
        let end = self.now();
        let io = loaded.saturating_sub(before);
        let digest = end.saturating_sub(loaded);
        for (field, count) in self.counts.iter().zip([1, bytes as u64, io, digest]) {
            field.fetch_add(count, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums_only_read_and_digest_intervals_and_resets_between_owners() {
        let meter = Meter::new(|| 81);
        meter.record(4096, 11, 59);
        meter.record(67, 39, 62);
        assert_eq!(meter.drain(), [2, 4163, 71, 41]);
        assert_eq!(meter.drain(), [0; 4]);
    }
}
