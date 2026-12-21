//! Allocation-free timing of frames and input batches through presentation.

/// Timestamps for one submitted snapshot, in monotonic seconds.
#[derive(Clone, Copy, Default)]
pub struct FrameStamp {
    started: f64,
    input: Option<f64>,
}

impl FrameStamp {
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
}

impl FrameTimings {
    /// Complete a frame that changed the output, using the submitted stamp.
    /// `end` is the end of present, measured by the same clock as the stamp.
    pub fn presented(&mut self, stamp: FrameStamp, end: f64) {
        self.frames.push(end - stamp.started);
        if let Some(input) = stamp.input {
            self.inputs.push(end - input);
        }
    }

    /// Return (frames, inputs) then reset. Each pair is (sample count, p95
    /// milliseconds), with (0, 0) indicating a period without samples.
    pub fn take(&mut self) -> ((usize, f64), (usize, f64)) {
        (self.frames.take(), self.inputs.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
