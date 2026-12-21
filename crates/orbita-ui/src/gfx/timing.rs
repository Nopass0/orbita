//! Allocation-free timing of frames and input batches through presentation.

/// Timestamps for one submitted snapshot, in monotonic seconds.
#[derive(Clone, Copy, Default)]
pub struct FrameStamp {
    started: f64,
    input: Option<f64>,
}

impl FrameStamp {
    /// Time at which the desktop started recording this exact snapshot.
    pub fn started(self) -> f64 { self.started }

    /// Record the start of UI composition and the poll time for user input,
    /// if any. Heartbeats and timer-only frames use `None`.
    pub fn new(started: f64, input: Option<f64>) -> Self {
        Self { started, input }
    }

    /// Coalesce a new snapshot with an earlier one still awaiting submission.
    /// Its first input still waits for a result even if the latest update was
    /// animation-only. A frame already handed to a worker keeps its own stamp.
    pub fn replacing(self, pending: Option<Self>) -> Self {
        Self {
            input: pending.and_then(|old| old.input).or(self.input),
            ..self
        }
    }
}

/// Phase durations in milliseconds, from desktop recording through GOP.
/// Positions are UI, pending snapshot, AP queue, raster, completed-frame
/// wait, and display copy. The slowest frame retains its own six durations.
#[derive(Default)]
pub struct RasterTimings {
    phases: [Samples; 6],
    longest: f64,
    slowest_ms: [f64; 6],
}

impl RasterTimings {
    /// Record one presented frame from its seven monotonic boundaries.
    /// Reject unordered timestamps together so each phase has the same set
    /// of frames, even if two CPUs temporarily disagree about the clock.
    pub fn presented(&mut self, boundaries: [f64; 7]) {
        if !boundaries.iter().all(|t| t.is_finite())
            || boundaries.windows(2).any(|pair| pair[0] > pair[1])
        {
            return;
        }
        let total = boundaries[6] - boundaries[0];
        for (i, pair) in boundaries.windows(2).enumerate() {
            let duration = pair[1] - pair[0];
            self.phases[i].push(duration);
            if total > self.longest { self.slowest_ms[i] = duration * 1000.; }
        }
        self.longest = self.longest.max(total);
    }

    /// Return the independent phase p95s and the phases of the single
    /// longest presentation in the reporting interval, then reset both.
    pub fn take(&mut self) -> Option<([f64; 6], [f64; 6])> {
        if self.phases[0].count == 0 { return None; }
        self.longest = 0.;
        let p95 = core::array::from_fn(|i| self.phases[i].take().1);
        Some((p95, core::mem::take(&mut self.slowest_ms)))
    }
}

const CAPACITY: usize = 256;

struct Samples {
    micros: [u32; CAPACITY],
    count: usize,
    cursor: usize,
}

impl Default for Samples {
    fn default() -> Self {
        Self { micros: [0; CAPACITY], count: 0, cursor: 0 }
    }
}

impl Samples {
    fn push(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < 0.0 { return; }
        self.micros[self.cursor] = (seconds * 1_000_000.0 + 0.5) as u32;
        self.cursor = (self.cursor + 1) % CAPACITY;
        self.count = (self.count + 1).min(CAPACITY);
    }

    fn take(&mut self) -> (usize, f64) {
        self.cursor = 0;
        let n = core::mem::take(&mut self.count);
        if n == 0 { return (0, 0.0); }
        let rank = (n * 95).div_ceil(100) - 1;
        let (_, p95, _) = self.micros[..n].select_nth_unstable(rank);
        (n, *p95 as f64 / 1000.0)
    }
}

/// Rolling samples of the latest 256 presented frames and 256 presented
/// input batches per reporting period. No heap allocation or per-pixel work.
#[derive(Default)]
pub struct FrameTimings {
    frames: Samples,
    inputs: Samples,
    total: u32,
    missed: u32,
    worst: f64,
}

impl FrameTimings {
    /// Complete a frame that changed the output, using the submitted stamp.
    /// `end` is the end of present, measured by the same clock as the stamp.
    pub fn presented(&mut self, stamp: FrameStamp, end: f64) {
        let elapsed = end - stamp.started;
        self.frames.push(elapsed);
        if elapsed.is_finite() && elapsed >= 0.0 {
            self.total += 1;
            self.missed += u32::from(elapsed > 1.0 / 60.0);
            self.worst = self.worst.max(elapsed);
        }
        if let Some(input) = stamp.input {
            self.inputs.push(end - input);
        }
    }

    /// All presentations since the last report, including ones outside the
    /// p95 ring. Returns total, frames slower than 1/60 s and worst time in ms.
    pub fn budget(&self) -> (u32, u32, f64) {
        (self.total, self.missed, self.worst * 1000.0)
    }

    /// Return (frames, inputs) then reset. Each pair is (sample count, p95
    /// milliseconds), with (0, 0) indicating a period without samples.
    pub fn take(&mut self) -> ((usize, f64), (usize, f64)) {
        self.total = 0;
        self.missed = 0;
        self.worst = 0.0;
        (self.frames.take(), self.inputs.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_phases_keep_one_slow_frames_costs_and_reject_clock_skew() {
        let mut t = RasterTimings::default();
        for _ in 0..300 {
            t.presented([0., 0.001, 0.002, 0.004, 0.010, 0.011, 0.012]);
        }
        t.presented([0., 0.002, 0.003, 0.053, 0.060, 0.061, 0.065]);
        t.presented([0., 0.001, 0.002, 0., 0.1, 0.2, 0.3]);
        let (p95, slowest) = t.take().unwrap();
        assert_eq!(p95, [1., 1., 2., 6., 1., 1.]);
        for (actual, expected) in slowest.into_iter().zip([2., 1., 50., 7., 1., 4.]) {
            assert!((actual - expected).abs() < 0.001);
        }
        assert!(t.take().is_none());
    }

    #[test]
    fn every_present_counts_even_after_percentile_window_wraps() {
        let mut times = FrameTimings::default();
        for delta in [0.028, 0.017, f64::NAN, -0.01] {
            times.presented(FrameStamp::default(), delta);
        }
        for _ in 0..300 { times.presented(FrameStamp::default(), 0.016); }
        assert_eq!(times.budget(), (302, 2, 28.0));
        assert_eq!(times.take().0, (256, 16.0));
        assert_eq!(times.budget(), (0, 0, 0.0));
    }

    #[test]
    fn busy_worker_keeps_the_submitted_stamp_and_first_pending_input() {
        let mut timings = FrameTimings::default();
        let running = FrameStamp::new(1.0, Some(0.997));
        let mut pending = None;
        for stamp in [
            FrameStamp::new(1.010, None),
            FrameStamp::new(1.014, Some(1.012)),
            FrameStamp::new(1.016, Some(1.015)),
            FrameStamp::new(1.019, None),
        ] {
            pending = Some(stamp.replacing(pending));
        }
        timings.presented(running, 1.020);
        assert_eq!(timings.take(), ((1, 20.0), (1, 23.0)));
        timings.presented(pending.unwrap(), 1.031);
        assert_eq!(timings.take(), ((1, 12.0), (1, 19.0)));
        assert_eq!(timings.take(), ((0, 0.0), (0, 0.0)));
    }

    #[test]
    fn p95_uses_nearest_rank_and_independent_bounded_windows() {
        let mut timings = FrameTimings::default();
        for i in 1..=300 {
            let start = i as f64;
            let stamp = FrameStamp::new(start, (i <= 20).then_some(start));
            timings.presented(stamp, start + start / 1000.0);
        }
        timings.presented(FrameStamp::new(4.0, None), 3.0);
        timings.presented(FrameStamp::new(4.0, Some(4.0)), f64::NAN);
        assert_eq!(timings.take(), ((256, 288.0), (20, 19.0)));
    }
}
