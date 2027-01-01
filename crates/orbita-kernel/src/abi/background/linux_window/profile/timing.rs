//! Fixed counters for a single selected USB file. All clocks are absolute
//! guest microseconds internally. Export only contiguous durations. The
//! per-window owner is never inferred from a filename or a later lookup.
use core::fmt;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    Queued,
    Checking,
    Opening,
    Running,
    Accepted,
    Finished,
    Invalid,
}

pub(crate) struct Timing {
    state: State,
    kind: u8,
    pid: u32,
    #[cfg(feature = "desktop-source-reader-root")]
    pub(crate) private_reader: Option<u32>,
    bytes: usize,
    start: u64,
    resident: u64,
    reader: u64,
    acquired: u64,
    ready: u64,
    queued: u64,
    check: u64,
    open: u64,
    mapped: u64,
    last: u64,
    active: u64,
    turns: u64,
    accepted: u64,
    #[cfg(feature = "desktop-usb-work")]
    pub(super) work: Option<super::work::Work>,
}

impl Timing {
    #[cfg(feature = "desktop-source-reader-root")]
    pub(crate) fn with_private_reader(mut self, pid: Option<u32>) -> Self {
        self.private_reader = pid.filter(|value| *value != 0);
        self
    }

    pub(crate) fn compact(
        start: u64,
        resident: u64,
        reader: u64,
        ready: u64,
        bytes: usize,
    ) -> Self {
        Self::new(0, start, resident, reader, reader, ready, bytes)
    }

    pub(crate) fn disk(start: u64, boundaries: [u64; 2], ready: u64, bytes: usize) -> Self {
        let [reader, acquired] = boundaries;
        let kind = if cfg!(feature = "desktop-usb-index") {
            2
        } else {
            1
        };
        Self::new(kind, start, start, reader, acquired, ready, bytes)
    }

    fn new(
        kind: u8,
        start: u64,
        resident: u64,
        reader: u64,
        acquired: u64,
        ready: u64,
        bytes: usize,
    ) -> Self {
        Self {
            state: if bytes != 0 && [start, resident, reader, acquired, ready].is_sorted() {
                State::Ready
            } else {
                State::Invalid
            },
            kind,
            bytes,
            start,
            resident,
            reader,
            acquired,
            ready,
            pid: 0,
            #[cfg(feature = "desktop-source-reader-root")]
            private_reader: None,
            queued: 0,
            check: 0,
            open: 0,
            mapped: 0,
            last: 0,
            active: 0,
            turns: 0,
            accepted: 0,
            #[cfg(feature = "desktop-usb-work")]
            work: None,
        }
    }

    fn step(&mut self, from: State, to: State, valid: bool) {
        self.state = if self.state == from && valid {
            to
        } else {
            State::Invalid
        };
    }

    pub(crate) fn queued(&mut self, pid: u32, now: u64) {
        self.step(State::Ready, State::Queued, pid != 0 && now >= self.ready);
        self.pid = pid;
        self.queued = now;
    }

    /// A failed launch is reportable only after a verified mapping, on
    /// the original job, before acceptance of any client frame.
    #[cfg(feature = "desktop-usb-outcome")]
    pub(crate) fn failed_owner(&self) -> Option<u32> {
        (self.state == State::Running && self.pid != 0 && self.turns > 0).then_some(self.pid)
    }

    pub(crate) fn checking(&mut self, now: u64) {
        self.step(State::Queued, State::Checking, now >= self.queued);
        self.check = now;
    }

    pub(crate) fn opening(&mut self, now: u64) {
        self.step(State::Checking, State::Opening, now >= self.check);
        self.open = now;
    }

    pub(crate) fn mapped(&mut self, now: u64) {
        self.step(State::Opening, State::Running, now >= self.open);
        self.mapped = now;
        self.last = now;
    }

    // Read only at the beginning of a normal scheduler turn. A finite
    // prefix is still useful if this turn never returns a buffer.
    #[cfg(feature = "desktop-usb-key-proof")]
    pub(crate) fn startup_sample(&self, owner: u32) -> Option<u64> {
        let limit = if cfg!(feature = "desktop-usb-origin") { 16384 } else { 4096 };
        (self.state == State::Running
            && self.pid == owner
            && self.turns <= limit
            && (self.turns == 0 || self.turns.is_power_of_two()
                || ((256..512).contains(&self.turns) && self.turns.is_multiple_of(32))))
        .then_some(self.turns)
    }

    /// A turn includes the live client and its kernel services. This is
    /// elapsed guest time inside advance_canvas, not a CPU cycle counter.
    pub(crate) fn turn(&mut self, start: u64, end: u64) {
        if self.state != State::Running
            || self.last > start
            || end < start
            || self.turns == u64::MAX
        {
            self.state = State::Invalid;
            return;
        }
        // Disjoint subranges of [mapped, end] cannot overflow.
        self.active += end - start;
        self.turns += 1;
        self.last = end;
    }

    pub(crate) fn accepted(&mut self, now: u64) {
        self.step(
            State::Running,
            State::Accepted,
            self.turns != 0 && now >= self.last,
        );
        self.accepted = now;
    }

    /// A later snapshot can replace the queued one before the desktop
    /// takes it. Retain the first accepted timestamp and report the actual
    /// ordinal delivered to the view, even when they refer to different frames.
    pub(crate) fn presented(&mut self, pid: u32, frame: u64, now: u64) -> Option<Receipt<'_>> {
        self.step(
            State::Accepted,
            State::Finished,
            self.pid == pid && frame != 0 && now >= self.accepted,
        );
        (self.state == State::Finished).then_some(Receipt {
            timing: self,
            frame,
            now,
        })
    }
}

pub(crate) struct Receipt<'a> {
    timing: &'a Timing,
    frame: u64,
    now: u64,
}

impl fmt::Display for Receipt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.timing;
        write!(
            f,
            "usb-open: pid={} kind={} system_bytes={} transfer_us={} reader_us={} archive_us={} system_us={}",
            t.pid,
            t.kind,
            t.bytes,
            t.resident - t.start,
            t.reader - t.resident,
            t.acquired - t.reader,
            t.ready - t.acquired
        )?;
        write!(
            f,
            " job_us={} queue_us={} recheck_us={} open_us={} turns={} active_us={} gap_us={}",
            t.queued - t.ready,
            t.check - t.queued,
            t.open - t.check,
            t.mapped - t.open,
            t.turns,
            t.active,
            t.last - t.mapped - t.active
        )?;
        write!(
            f,
            " snapshot_us={} accepted_us={} frame={} handoff_us={} submitted_us={}",
            t.accepted - t.last,
            t.accepted - t.start,
            self.frame,
            self.now - t.accepted,
            self.now - t.start
        )
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
