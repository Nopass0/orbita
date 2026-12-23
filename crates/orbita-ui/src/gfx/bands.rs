//! Disjoint row ranges for the software compositor. The backing storage
//! for each range persists across frames, independent of which CPU paints it.
use crate::Rect;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_BANDS: usize = 16;

/// One optional wake-up behind an occupied helper when the primary painter
/// would otherwise be alone. The notification never holds a frame or owns a
/// strip. A late helper must acquire the latest frame and claim its own work.
#[derive(Default)]
pub struct DeferredPainter(AtomicBool);

impl DeferredPainter {
    /// Create an idle notification slot.
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// Try to schedule a single helper. Leave at least one application
    /// processor outside this request. A full scheduler queue returns the
    /// notification slot immediately so later frames can try again.
    pub fn schedule(&self, workers: usize, wanted: usize, active: usize, submit: impl FnOnce() -> bool) -> bool {
        if workers < 3 || wanted < 2 || active != 1
            || self.0.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_err()
        {
            return false;
        }
        if submit() {
            return true;
        }
        self.started();
        false
    }

    /// Retire the pending wake-up before looking for actual work.
    pub fn started(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A frame-local work list. Rebuild only after all readers have returned.
pub struct Bands {
    height: usize,
    count: usize,
    order: [usize; MAX_BANDS],
    active: usize,
    next: AtomicUsize,
}

impl Bands {
    /// Leave enough rows per band to reuse the lower-layer cache. Use
    /// extra bands for large screens to balance uneven window layouts.
    pub fn new(height: usize, workers: usize) -> Self {
        let count = if workers < 2 {
            1
        } else {
            workers
                .saturating_mul(2)
                .min(MAX_BANDS)
                .min((height / 128).max(2))
        };
        Self {
            height,
            count: count.min(height),
            order: [0; MAX_BANDS],
            active: 0,
            next: AtomicUsize::new(0),
        }
    }

    /// Number of persistent pixel buffers required.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Non-overlapping half-open physical scanline range of a buffer.
    pub fn rows(&self, index: usize) -> core::ops::Range<usize> {
        assert!(index < self.count);
        let boundary = |i| self.height * i / self.count;
        boundary(index)..boundary(index + 1)
    }

    /// Order dirty bands by decreasing pixel count. Returns the number of
    /// useful painters including the caller. Caret updates stay local.
    pub fn prepare(&mut self, damage: &[Rect]) -> usize {
        self.active = 0;
        let mut parallelism = 0;
        *self.next.get_mut() = 0;
        let mut cost = [0.0; MAX_BANDS];
        for i in 0..self.count {
            let rows = self.rows(i);
            let mut area = 0.0;
            for r in damage {
                let start = r.y.max(rows.start as f32);
                let end = r.bottom().min(rows.end as f32);
                if start < end && r.w > 0.0 {
                    area += (end - start) * r.w;
                }
            }
            if area <= 0.0 {
                continue;
            }
            // Scattered labels, icons and controls each require a separate
            // walk of the display list. Share those passes across idle CPUs
            // even when their combined pixel area is small. A caret or one
            // pointer update should still stay on the primary worker.
            parallelism += usize::from(area >= 32768.0 || (damage.len() >= 6 && area >= 2048.0));
            let at = cost[..self.active].partition_point(|&c| c >= area);
            self.order.copy_within(at..self.active, at + 1);
            cost.copy_within(at..self.active, at + 1);
            cost[at] = area;
            self.order[at] = i;
            self.active += 1;
        }
        parallelism.max(usize::from(self.active != 0))
    }

    /// Take a dirty buffer index exactly once. Publication of the immutable
    /// plan and joining painters are handled by the caller.
    pub fn claim(&self) -> Option<usize> {
        self.order[..self.active]
            .get(self.next.fetch_add(1, Ordering::Relaxed))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn ranges_tile_the_frame_without_losing_odd_or_short_tails() {
        for h in [0, 1, 127, 501, 1080, 2161] {
            for workers in 0..=9 {
                let bands = Bands::new(h, workers);
                assert!((0..bands.count()).flat_map(|i| bands.rows(i)).eq(0..h));
            }
        }
    }

    #[test]
    fn partial_changes_skip_clean_bands_and_prioritize_work() {
        let mut b = Bands::new(1080, 3);
        assert_eq!(b.count(), 6);
        assert_eq!(b.prepare(&[Rect::new(3., 175., 2., 12.)]), 1);
        assert_eq!(b.claim(), Some(1));
        assert_eq!(b.claim(), Some(0));
        assert_eq!(b.claim(), None);
        assert_eq!(b.prepare(&[Rect::new(0., 720., 1000., 359.)]), 2);
        assert_eq!(b.claim(), Some(4));
        assert_eq!(b.claim(), Some(5));
        assert_eq!(b.claim(), None);
        assert_eq!(b.prepare(&[]), 0);
        assert_eq!(b.claim(), None);
    }

    #[test]
    fn delayed_wakeup_is_bounded_and_recovers_after_a_full_queue() {
        let admission = DeferredPainter::new();
        for (workers, wanted, active) in [(2, 4, 1), (3, 1, 1), (3, 3, 2)] {
            assert!(!admission.schedule(workers, wanted, active, || unreachable!()));
        }
        assert!(!admission.schedule(3, 8, 1, || false));
        assert!(admission.schedule(3, 8, 1, || true));
        for _ in 0..100 {
            assert!(!admission.schedule(3, 8, 1, || unreachable!()));
        }
        admission.started();
        assert!(admission.schedule(3, 8, 1, || {
            admission.started();
            true
        }));
        assert!(admission.schedule(3, 8, 1, || true));
    }

    #[test]
    fn late_helper_never_delays_or_reopens_a_published_frame() {
        use alloc::sync::Arc;
        for early in [false, true] {
            let mut plan = Bands::new(1080, 3);
            plan.prepare(&[Rect::new(0., 0., 1920., 1080.)]);
            let owner = Arc::new(plan);
            let ticket = Arc::downgrade(&owner);
            let helper = early.then(|| ticket.upgrade().unwrap());
            let mut claimed = Vec::new();
            if let Some(ap) = &helper { claimed.push(ap.claim().unwrap()); }
            claimed.extend(core::iter::from_fn(|| owner.claim()));
            let done = Arc::into_inner(owner);
            assert_eq!(done.is_some(), !early);
            let complete = done.or_else(|| Arc::into_inner(helper.unwrap())).unwrap();
            assert!(ticket.upgrade().is_none());
            claimed.sort_unstable();
            assert!(claimed.into_iter().eq(0..complete.count()));
        }
    }

    #[test]
    fn scattered_controls_share_work_but_small_markers_stay_local() {
        let mut bands = Bands::new(1080, 3);
        let mut regions: Vec<_> = (0..6)
            .map(|i| Rect::new(30., 15. + i as f32 * 180., 2., 12.))
            .collect();
        assert_eq!(bands.prepare(&regions), 1);
        for i in [0, 2, 5] {
            regions[i].w = 56.;
            regions[i].h = 42.;
        }
        assert_eq!(bands.prepare(&regions), 3);
        assert_eq!(bands.prepare(&regions[..3]), 1);
    }

    #[test]
    fn several_painters_take_every_strip_once_across_reused_frames() {
        let mut b = Bands::new(2161, 8);
        for _ in 0..8 {
            assert_eq!(b.prepare(&[Rect::new(0., 0., 3840., 2161.)]), 16);
            let mut claims = std::thread::scope(|s| {
                let handles: Vec<_> = (0..5)
                    .map(|_| s.spawn(|| core::iter::from_fn(|| b.claim()).collect::<Vec<_>>()))
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap())
                    .collect::<Vec<_>>()
            });
            claims.sort_unstable();
            assert!(claims.into_iter().eq(0..b.count()));
        }
    }
}
