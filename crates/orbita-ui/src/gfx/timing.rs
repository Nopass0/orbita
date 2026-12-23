//! Allocation-free timing of frames and input batches through presentation.

/// Timestamps for one submitted snapshot, in monotonic seconds.
#[derive(Clone, Copy, Default)]
pub struct FrameStamp {
    started: f64,
    input: Option<f64>,
    coalesced: u32,
}

impl FrameStamp {
    /// Time at which the desktop started recording this exact snapshot.
    pub fn started(self) -> f64 { self.started }

    /// Record the start of UI composition and the poll time for user input,
    /// if any. Heartbeats and timer-only frames use `None`.
    pub fn new(started: f64, input: Option<f64>) -> Self {
        Self { started, input, coalesced: 0 }
    }

    /// Coalesce a new snapshot with an earlier one still awaiting submission.
    /// Its first input still waits for a result even if the latest update was
    /// animation-only. A frame already handed to a worker keeps its own stamp.
    pub fn replacing(self, pending: Option<Self>) -> Self {
        Self {
            input: pending.and_then(|old| old.input).or(self.input),
            coalesced: pending.map_or(self.coalesced, |old|
                self.coalesced.saturating_add(old.coalesced).saturating_add(1)),
            ..self
        }
    }
}

/// Coalesce absolute window motion before recording while a raster is
/// running and another recording is already waiting. Release after at
/// most one quarter of a 60 Hz period, even if the renderer is stalled.
#[derive(Default)]
pub struct DragBatch(Option<f64>);

impl DragBatch {
    /// Pass `motion_only` only for a captured title drag without other input,
    /// app updates, screen changes or button edges. A false result requires
    /// the caller to consume [Self::take] immediately.
    pub fn defer(&mut self, now: f64, motion_only: bool, backlogged: bool) -> bool {
        if !motion_only || !backlogged || !now.is_finite() { return false; }
        let first = *self.0.get_or_insert(now);
        now >= first && now - first < 1. / 240.
    }

    /// First input poll in a deferred group, retained for end-to-end timing.
    pub fn take(&mut self) -> Option<f64> {
        self.0.take()
    }
}

/// Time from a desktop selection to completion of the matching display
/// update. This can span many frames, including asynchronous decoding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionDelay {
    /// Input or request to the first recording using the selected resource.
    pub prepare_ms: f64,
    /// First qualifying recording through actual display, including time
    /// spent waiting for background composition and the final GOP transfer.
    pub display_ms: f64,
    /// Complete request-to-display delay in milliseconds.
    pub total_ms: f64,
}

/// Track a single selected value through an asynchronous compositor. The
/// latest request supersedes earlier ones. Repeated recordings during a
/// pending decode cannot advance the timer's initial timestamp.
pub struct SelectionTimer<T> {
    selected: T,
    start: Option<f64>,
    recorded: Option<(u32, f64, f64)>,
}

impl<T: Copy + PartialEq> SelectionTimer<T> {
    /// The initial boot choice is a baseline, not an interactive selection.
    pub fn new(selected: T) -> Self {
        Self { selected, start: None, recorded: None }
    }

    /// Observe a choice after recording a desktop frame. Pass a key only
    /// when the recorded wallpaper and theme match the requested values.
    pub fn record(&mut self, selected: T, key: Option<u32>, stamp: FrameStamp, now: f64) {
        if self.selected != selected {
            self.selected = selected;
            self.start = Some(stamp.input.filter(|&t| t.is_finite() && t <= stamp.started)
                .unwrap_or(stamp.started));
            self.recorded = None;
        }
        if self.start.is_none() { return; }
        let Some(key) = key.filter(|&k| k != 0) else {
            self.recorded = None;
            return;
        };
        if self.recorded.is_none_or(|(old, _, _)| old != key) {
            self.recorded = Some((key, stamp.started, now));
        }
    }

    /// Only the matching finished frame closes the request. The same
    /// wallpaper key may occur in both themes, so also reject old frames.
    pub fn presented(&mut self, key: u32, stamp: FrameStamp, end: f64) -> Option<(T, SelectionDelay)> {
        let (desired, first_frame, recorded) = self.recorded?;
        let start = self.start?;
        if key != desired || stamp.started < first_frame || recorded < start || end < recorded
            || ![start, first_frame, recorded, stamp.started, end].iter().all(|t| t.is_finite())
        {
            return None;
        }
        self.start = None;
        self.recorded = None;
        Some((self.selected, SelectionDelay {
            prepare_ms: (recorded - start) * 1000.,
            display_ms: (end - recorded) * 1000.,
            total_ms: (end - start) * 1000.,
        }))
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

/// A bounded, allocation-free FIFO for finished display diagnostics.
/// Use one external lock around [Self::submit] and [Self::take_next].
/// The consumer must release that lock before writing to a slow device.
pub struct ReportQueue<T> {
    slots: [Option<T>; 16],
    head: usize,
    len: usize,
    scheduled: bool,
}

impl<T> Default for ReportQueue<T> {
    fn default() -> Self { Self::new() }
}

impl<T> ReportQueue<T> {
    /// A statically initializable, empty queue.
    pub const fn new() -> Self {
        Self { slots: [const { None }; 16], head: 0, len: 0, scheduled: false }
    }

    /// Start a consumer if none is running. The scheduler must not call
    /// back into the queue synchronously. An unavailable worker or a full
    /// queue returns the original report for ordered synchronous fallback.
    pub fn submit(&mut self, value: T, start: impl FnOnce() -> bool) -> Result<(), T> {
        if self.len == self.slots.len() || (!self.scheduled && !start()) {
            return Err(value);
        }
        let slot = (self.head + self.len) % self.slots.len();
        self.slots[slot] = Some(value);
        self.len += 1;
        self.scheduled = true;
        Ok(())
    }

    /// Take the next report. A consumer stays scheduled until it observes
    /// an empty queue, including while it is writing the preceding item.
    pub fn take_next(&mut self) -> Option<T> {
        if self.len == 0 {
            self.scheduled = false;
            return None;
        }
        self.len -= 1;
        let value = self.slots[self.head].take();
        self.head = (self.head + 1) % self.slots.len();
        value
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
    gaps: Samples,
    last_presentation: Option<f64>,
    previous_interval: Option<f64>,
    boundary_gap: f64,
    long_gaps: u32,
    worst_gap: f64,
    total: u32,
    missed: u32,
    worst: f64,
    tails: FrameTails,
}

/// Whole-interval counters for stalls which can disappear from the p95 ring.
/// One period at 60 Hz is 16.67 ms. Thresholds use unrounded timestamps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTails {
    /// Presented frames which took more than two periods.
    pub frames_over_two: u32,
    /// Presented frames which took more than three periods.
    pub frames_over_three: u32,
    /// Intervals longer than two periods, including idle time.
    pub gaps_over_two: u32,
    /// Total input batches presented, including those outside the sample ring.
    pub input_batches: u32,
    /// Input batches that waited longer than one period for presentation.
    pub inputs_over_one: u32,
    /// Input batches that waited longer than two periods for presentation.
    pub inputs_over_two: u32,
    /// Worst age in ms of the first input in any presented batch.
    pub max_input_ms: f64,
    /// Pending recordings superseded by a newer snapshot before rasterization.
    pub coalesced: u32,
}

/// Immutable interval copied to the diagnostics worker. All fields refer
/// to the same completed interval even if printing overlaps the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameReport {
    /// Complete stall and input counts, independent of the sample ring.
    pub tails: FrameTails,
    /// Actual presentations, including those outside the sample ring.
    pub presented: u32,
    /// Number of presentations per second over the entire interval.
    pub per_second: f64,
    /// Frames whose duration exceeded the 60 Hz budget.
    pub over_60hz: u32,
    /// Longest frame in milliseconds.
    pub max_ms: f64,
    /// Bounded frame sample count and nearest-rank 95th percentile in ms.
    pub frame: (usize, f64),
    /// Bounded input sample count and nearest-rank 95th percentile in ms.
    pub input: (usize, f64),
    /// Gaps between consecutive presentations within the interval, in ms.
    pub gap: (usize, f64),
    /// Gaps longer than 1/60 s, including periods with no pending input.
    pub gaps_over_60hz: u32,
    /// Longest interval between presentations in ms.
    pub max_gap_ms: f64,
    /// Seconds from the prior interval's last presentation to this interval's
    /// first one. Zero before two valid samples. Excluded from the p95 ring
    /// to keep each period independent, reported for continuous-motion tests.
    pub boundary_gap: f64,
}

impl FrameTimings {
    /// Finish one interval and reset its counters before scheduling I/O.
    /// A missing or invalid elapsed time is reported as a zero rate.
    pub fn close_interval(&mut self, elapsed: f64) -> FrameReport {
        let (presented, over_60hz, max_ms) = self.budget();
        let (gaps_over_60hz, max_gap_ms) = (self.long_gaps, self.worst_gap * 1000.);
        let gap = self.gaps.take();
        let tails = core::mem::take(&mut self.tails);
        let previous = self.last_presentation.or(self.previous_interval);
        let boundary_gap = self.boundary_gap;
        let (frame, input) = self.take();
        self.previous_interval = previous;
        let per_second = if elapsed > 0. && elapsed.is_finite() { presented as f64 / elapsed } else { 0. };
        FrameReport {
            tails, presented, per_second, over_60hz, max_ms, frame, input,
            gap, gaps_over_60hz, max_gap_ms, boundary_gap,
        }
    }

    /// Complete a frame that changed the output, using the submitted stamp.
    /// `end` is the end of present, measured by the same clock as the stamp.
    pub fn presented(&mut self, stamp: FrameStamp, end: f64) {
        let elapsed = end - stamp.started;
        self.frames.push(elapsed);
        if elapsed.is_finite() && elapsed >= 0.0 {
            // A fast frame after a long pause still missed a display
            // opportunity. Measure the gap independently of the frame cost.
            if let Some(last) = self.previous_interval.take() && end > last {
                self.boundary_gap = end - last;
            }
            if let Some(previous) = self.last_presentation.replace(end) && end > previous {
                let gap = end - previous;
                self.gaps.push(gap);
                self.long_gaps += u32::from(gap > 1.0 / 60.0);
                self.tails.gaps_over_two += u32::from(gap > 2. / 60.);
                self.worst_gap = self.worst_gap.max(gap);
            }
            self.total += 1;
            self.tails.coalesced = self.tails.coalesced.saturating_add(stamp.coalesced);
            self.tails.frames_over_two += u32::from(elapsed > 2. / 60.);
            self.tails.frames_over_three += u32::from(elapsed > 3. / 60.);
            self.missed += u32::from(elapsed > 1.0 / 60.0);
            self.worst = self.worst.max(elapsed);
        }
        if let Some(input) = stamp.input {
            let age = end - input;
            self.inputs.push(age);
            if age.is_finite() && age >= 0. {
                self.tails.input_batches += 1;
                self.tails.inputs_over_one += u32::from(age > 1. / 60.);
                self.tails.inputs_over_two += u32::from(age > 2. / 60.);
                self.tails.max_input_ms = self.tails.max_input_ms.max(age * 1000.);
            }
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
        self.tails = FrameTails::default();
        self.total = 0;
        self.last_presentation = None;
        self.previous_interval = None;
        self.boundary_gap = 0.;
        self.gaps.count = 0;
        self.gaps.cursor = 0;
        self.long_gaps = 0;
        self.worst_gap = 0.;
        self.missed = 0;
        self.worst = 0.0;
        (self.frames.take(), self.inputs.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_recordings_wait_only_for_a_short_backlog_and_never_swallow_a_release() {
        let mut drag = DragBatch::default();
        assert!(!drag.defer(1., true, false));
        assert_eq!(drag.take(), None);
        for (motion, busy, delay) in [(false, true, 0.002), (true, false, 0.002), (true, true, 0.005)] {
            assert!(drag.defer(2., true, true));
            assert!(drag.defer(2.001, true, true));
            assert!(!drag.defer(2. + delay, motion, busy));
            assert_eq!(drag.take(), Some(2.));
            assert_eq!(drag.take(), None);
        }
        assert!(drag.defer(3., true, true));
        assert!(!drag.defer(2.9, true, true));
        assert_eq!(drag.take(), Some(3.));
    }

    #[test]
    fn selection_delay_counts_decode_intermediate_frames_and_final_gop_wait() {
        let mut timer = SelectionTimer::new("stock");
        let old = FrameStamp::new(1., None);
        timer.record("stock", Some(11), old, 1.001);
        assert!(timer.presented(11, old, 1.008).is_none());
        let request = FrameStamp::new(2., Some(1.995));
        timer.record("lagoon", None, request, 2.002);
        timer.record("lagoon", None, FrameStamp::new(2.05, None), 2.052);
        assert!(timer.presented(11, request, 2.053).is_none());
        let ready = FrameStamp::new(2.1, None);
        timer.record("lagoon", Some(22), ready, 2.105);
        assert!(timer.presented(11, ready, 2.108).is_none());
        assert!(timer.presented(22, old, 2.109).is_none());
        let last = FrameStamp::new(2.16, None);
        timer.record("lagoon", Some(22), last, 2.161);
        let (selected, delay) = timer.presented(22, last, 2.18).unwrap();
        assert_eq!(selected, "lagoon");
        assert!((delay.prepare_ms - 110.).abs() < 0.001);
        assert!((delay.display_ms - 75.).abs() < 0.001);
        assert!((delay.total_ms - 185.).abs() < 0.001);
        assert!(timer.presented(22, last, 2.19).is_none());
    }

    #[test]
    fn a_new_choice_supersedes_an_in_flight_frame_even_with_the_same_key() {
        let mut timer = SelectionTimer::new(0);
        let old = FrameStamp::new(1., None);
        let latest = FrameStamp::new(1.02, None);
        timer.record(1, Some(10), old, 1.001);
        timer.record(2, Some(10), latest, 1.021);
        assert!(timer.presented(10, old, 1.023).is_none());
        assert!(timer.presented(10, latest, f64::NAN).is_none());
        let (value, delay) = timer.presented(10, latest, 1.03).unwrap();
        assert_eq!(value, 2);
        assert!((delay.total_ms - 10.).abs() < 0.001);
    }

    #[test]
    fn serial_queue_preserves_order_with_busy_workers_and_saturation() {
        let mut queue = ReportQueue::new();
        assert_eq!(queue.submit(100, || false), Err(100));
        assert_eq!(queue.take_next(), None);
        assert_eq!(queue.submit(0, || true), Ok(()));
        assert_eq!(queue.take_next(), Some(0));
        // The first writer is still printing. Arrival of another report
        // must not wake a second writer or strand the new entry.
        for i in 1..=16 {
            assert_eq!(queue.submit(i, || panic!("duplicate worker")), Ok(()));
        }
        assert_eq!(queue.submit(17, || panic!("queue full")), Err(17));
        for i in 1..=16 { assert_eq!(queue.take_next(), Some(i)); }
        assert_eq!(queue.take_next(), None);
        assert_eq!(queue.submit(18, || false), Err(18));
        assert_eq!(queue.submit(19, || true), Ok(()));
        assert_eq!(queue.take_next(), Some(19));
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn gap_crossing_a_report_boundary_survives_an_empty_report_and_fast_followups() {
        let mut t = FrameTimings::default();
        t.presented(FrameStamp::new(1., None), 1.001);
        assert_eq!(t.close_interval(1.).boundary_gap, 0.);
        assert_eq!(t.close_interval(1.).boundary_gap, 0.);
        t.presented(FrameStamp::new(2., None), f64::NAN);
        for i in 0..300 {
            let start = 2.1 + i as f64 * 0.008;
            t.presented(FrameStamp::new(start, None), start + 0.001);
        }
        let report = t.close_interval(3.);
        assert_eq!(report.gaps_over_60hz, 0);
        assert!((report.boundary_gap - 1.1).abs() < 0.000001);
        t.take();
        t.presented(FrameStamp::new(5., None), 5.001);
        assert_eq!(t.close_interval(1.).boundary_gap, 0.);
    }

    #[test]
    fn a_long_pause_between_fast_frames_is_visible_even_after_the_ring_wraps() {
        let mut t = FrameTimings::default();
        t.presented(FrameStamp::default(), 0.001);
        for i in 0..300 {
            let start = 0.05 + i as f64 * 0.01;
            t.presented(FrameStamp::new(start, None), start + 0.001);
        }
        let report = t.close_interval(4.);
        assert_eq!(report.over_60hz, 0);
        assert_eq!(report.gaps_over_60hz, 1);
        assert!((report.max_gap_ms - 50.).abs() < 0.001);
        assert_eq!(report.gap, (256, 10.));
        t.presented(FrameStamp::new(8., None), 8.001);
        assert_eq!(t.close_interval(4.).gap, (0, 0.));
    }

    #[test]
    fn delayed_report_keeps_its_own_samples_and_includes_every_miss() {
        let mut t = FrameTimings::default();
        t.presented(FrameStamp::new(0., Some(0.)), 0.032);
        for _ in 0..299 { t.presented(FrameStamp::default(), 0.008); }
        let report = t.close_interval(5.);
        assert_eq!(t.close_interval(5.), FrameReport::default());
        t.presented(FrameStamp::default(), 0.099);
        assert_eq!(t.close_interval(0.).per_second, 0.);
        assert_eq!(report, FrameReport {
            presented: 300, per_second: 60., over_60hz: 1, max_ms: 32.,
            frame: (256, 8.), input: (1, 32.),
            tails: FrameTails { input_batches: 1, inputs_over_one: 1, max_input_ms: 32., ..Default::default() },
            ..FrameReport::default()
        });
    }

    #[test]
    fn tail_counts_preserve_first_input_and_old_stalls_after_wrapping() {
        let mut timings = FrameTimings::default();
        let first = FrameStamp::new(0.001, Some(0.));
        let middle = FrameStamp::new(0.002, None).replacing(Some(first));
        let last = FrameStamp::new(0.003, Some(0.002)).replacing(Some(middle));
        timings.presented(last, 0.062);
        for i in 0..300 {
            let start = 0.1 + i as f64 * 0.008;
            timings.presented(FrameStamp::new(start, Some(start)), start + 0.001);
        }
        let report = timings.close_interval(3.);
        assert_eq!(report.frame, (256, 1.));
        assert_eq!(report.input, (256, 1.));
        assert_eq!(report.tails, FrameTails {
            frames_over_two: 1, frames_over_three: 1, gaps_over_two: 1, input_batches: 301,
            inputs_over_one: 1, inputs_over_two: 1, max_input_ms: 62., coalesced: 2,
        });
        timings.presented(FrameStamp::new(3., Some(f64::NAN)), 3.001);
        assert_eq!(timings.close_interval(1.).tails, FrameTails::default());
    }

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
