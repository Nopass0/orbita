//! Intervals between dispatch and observation of completion, in frame-clock
//! milliseconds. No per-request phase or wall clock is inferred here.
use super::Network;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub start: u64,
    pub end: u64,
}

impl Span {
    pub fn contains(self, ms: u64) -> bool {
        self.start <= ms && ms < self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scale {
    pub bounds: Span,
    longest: u64,
    pub peak: usize,
}

impl Scale {
    /// Zoom to the matching rows but keep their original time coordinates.
    /// Peak concurrency can increase only at a start. The bounded scan (64
    /// records) runs on revision or filter changes, never on a steady frame.
    pub fn visible(network: &Network, indices: &[usize]) -> Option<Self> {
        let spans = indices
            .iter()
            .filter_map(|&i| network.span(&network.rows[i]));
        let mut bounds = spans.clone().next()?;
        let mut longest = 0;
        let mut peak = 0;
        for span in spans.clone() {
            bounds.start = bounds.start.min(span.start);
            bounds.end = bounds.end.max(span.end);
            longest = longest.max(span.end - span.start);
            if span.start < span.end {
                let active = spans.clone().filter(|s| s.contains(span.start)).count();
                peak = peak.max(active);
            }
        }
        Some(Self {
            bounds,
            longest,
            peak,
        })
    }

    /// Coordinates in a single row's track, with identical axes for all
    /// matching rows. Keep a point at the far edge on the track even when
    /// the duration is below a pixel or both clocks land in the same frame.
    pub fn bar(self, span: Span, width: f32, waterfall: bool) -> (f32, f32) {
        if !width.is_finite() || width <= 0. {
            return (0., 0.);
        }
        let elapsed = span.end - span.start;
        if !waterfall {
            return (0., width * (elapsed as f32 / self.longest.max(1) as f32));
        }
        let total = (self.bounds.end - self.bounds.start).max(1) as f64;
        let from = (span.start - self.bounds.start) as f64 / total;
        let length = (width * (elapsed as f64 / total) as f32).max(3.).min(width);
        let x = (width * from as f32).min(width - length);
        (x, length)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Reply;
    use super::*;

    fn sample(net: &mut Network, start: u64, end: u64) {
        net.record(
            "https://test.example/clip?private",
            "Fetch",
            "GET",
            Reply::Failed("private"),
            (start, end),
        );
    }

    #[test]
    fn late_completion_moves_origin_but_ring_eviction_and_filtering_do_not() {
        let mut net = Network::default();
        sample(&mut net, 110, 130);
        assert_eq!(net.span(&net.rows[0]), Some(Span { start: 0, end: 20 }));
        sample(&mut net, 100, 135);
        assert_eq!(net.span(&net.rows[0]), Some(Span { start: 10, end: 30 }));
        assert_eq!(
            Scale::visible(&net, &[0]).unwrap().bounds,
            Span { start: 10, end: 30 }
        );
        for i in 0..64 {
            sample(&mut net, 200 + i, 201 + i);
        }
        assert_eq!(
            net.span(&net.rows[0]),
            Some(Span {
                start: 100,
                end: 101
            })
        );
        net.clear();
        sample(&mut net, 330, 335);
        assert_eq!(net.span(&net.rows[0]), Some(Span { start: 0, end: 5 }));
    }

    #[test]
    fn unknown_and_unlogged_clocks_do_not_move_the_axis_or_fabricate_a_zero() {
        let mut net = Network::default();
        sample(&mut net, 0, 10);
        sample(&mut net, 10, 9);
        assert!(Scale::visible(&net, &[0, 1]).is_none());
        net.record("file:///private", "Doc", "GET", Reply::Blocked, (1, 20));
        net.record(
            "https://test.example/",
            "Doc",
            "GET",
            Reply::Response(&super::super::super::HttpProgress::Receiving {
                received: 2,
                total: None,
            }),
            (2, 21),
        );
        sample(&mut net, 123, 123);
        assert_eq!(net.rows.len(), 3);
        let scale = Scale::visible(&net, &[0, 1, 2]).unwrap();
        assert_eq!(scale.bounds, Span { start: 0, end: 0 });
        assert_eq!(scale.peak, 0);
        assert_eq!(scale.bar(scale.bounds, 65., true), (0., 3.));
        assert_eq!(scale.bar(scale.bounds, 65., false), (0., 0.));
    }

    #[test]
    fn touching_intervals_do_not_overlap_and_peak_counts_only_visible_activity() {
        let mut net = Network::default();
        for (start, end) in [(10, 40), (40, 40), (40, 60), (20, 80), (75, 90)] {
            sample(&mut net, start, end);
        }
        let all = Scale::visible(&net, &[0, 1, 2, 3, 4]).unwrap();
        assert_eq!(net.overlaps(&net.rows[1]), 0);
        assert_eq!(net.overlaps(&net.rows[3]), 3);
        assert_eq!(all.peak, 2);
        let filtered = Scale::visible(&net, &[4, 1, 0, 2]).unwrap();
        assert_eq!(filtered.peak, 1);
        let span = net.span(&net.rows[2]).unwrap();
        assert_eq!(all.bar(span, 160., true), (60., 40.));
        assert_eq!(all.bar(span, 150., false), (0., 50.));
        assert_eq!(filtered.bar(span, 150., false), (0., 100.));
    }

    #[test]
    fn near_counter_limit_tiny_transfers_and_zero_time_at_end_stay_inside_track() {
        let mut net = Network::default();
        sample(&mut net, 1, 2);
        sample(&mut net, u64::MAX - 52, u64::MAX - 2);
        sample(&mut net, u64::MAX - 2, u64::MAX);
        sample(&mut net, u64::MAX, u64::MAX);
        let scale = Scale::visible(&net, &[1, 2, 3]).unwrap();
        assert_eq!(scale.bounds.end, u64::MAX - 1);
        let part = net.span(&net.rows[2]).unwrap();
        assert_eq!(scale.bar(part, 104., true), (100., 4.));
        let point = net.span(&net.rows[3]).unwrap();
        assert_eq!(scale.bar(point, 104., true), (101., 3.));
        assert_eq!(scale.bar(point, 2., true), (0., 2.));
        assert_eq!(scale.bar(point, 0., true), (0., 0.));
    }
}
