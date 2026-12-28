//! Test-kit-only breakdown of the time between foreground scheduling turns.
//! Only the BSP touches this meter. A dormant sample never reads the clock.
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use orbita_platform::log_line_fmt;

// The BSP records the start of the exact snapshot it just displayed.
// A queued AP frame or a clean pass must not release a pending profile.
static PRESENTED: AtomicU64 = AtomicU64::new(0);

pub(crate) static SUBMISSION: super::telegram_log::submission::Meter =
    super::telegram_log::submission::Meter::new();

pub(super) fn presented(stamp: orbita_ui::gfx::timing::FrameStamp, done: f64) {
    SUBMISSION.present(stamp.started(), done);
    PRESENTED.store(stamp.started().to_bits(), Relaxed);
}

pub(crate) fn displayed_start() -> f64 {
    f64::from_bits(PRESENTED.load(Relaxed))
}

static LAST: AtomicU64 = AtomicU64::new(0);
static SUM: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
static POLLS: AtomicU64 = AtomicU64::new(0);

// A clean frame is still recorded and compared against the last scene.
// Track that work separately from frames submitted to the display.
static DRAW: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

pub(super) fn frame(updated: bool, slow_idle: bool, start: f64, built: f64, end: f64) {
    if LAST.load(Relaxed) == 0 {
        return;
    }
    let slot = if updated { 0 } else { 3 };
    DRAW[slot].fetch_add(1, Relaxed);
    DRAW[slot + 1].fetch_add(((built - start) * 1_000_000.) as u64, Relaxed);
    DRAW[slot + 2].fetch_add(((end - built) * 1_000_000.) as u64, Relaxed);
    if slow_idle {
        DRAW[6].fetch_add(1, Relaxed);
    }
}

#[repr(usize)]
pub(super) enum Part {
    Draw,
    Service,
    Network,
    Disk,
    Display,
    Keyboard,
    Pointer,
    Poll,
    Bridge,
    Changes,
    Layout,
    Idle,
}

pub(crate) fn begin(at: u64) {
    for counter in SUM.iter().chain(&DRAW) {
        counter.store(0, Relaxed);
    }
    POLLS.store(0, Relaxed);
    resume(at);
}

pub(crate) fn resume(at: u64) {
    LAST.store(at, Relaxed);
}

pub(super) fn charge(part: Part) {
    let last = LAST.load(Relaxed);
    if last != 0 {
        let now = (super::now_s() * 1_000_000.) as u64;
        LAST.store(now, Relaxed);
        if matches!(part, Part::Poll) {
            POLLS.fetch_add(1, Relaxed);
        }
        SUM[part as usize].fetch_add(now.saturating_sub(last), Relaxed);
    }
}

pub(crate) fn pause(at: u64) {
    let last = LAST.swap(0, Relaxed);
    if last != 0 {
        SUM[Part::Poll as usize].fetch_add(at.saturating_sub(last), Relaxed);
    }
}

pub(crate) fn finish(phase: &str) {
    let [draw,service,network,disk,display,keyboard,pointer,poll,bridge,changes,layout,idle] =
        SUM.each_ref().map(|n| n.load(Relaxed));
    let polls = POLLS.load(Relaxed);
    let [submitted, build, render, clean, clean_build, clean_render, quiet] =
        DRAW.each_ref().map(|n| n.load(Relaxed));
    log_line_fmt(format_args!(
        "linux: Telegram {phase}draw us submitted={submitted} build={build} render={render} clean={clean} clean_build={clean_build} clean_render={clean_render} quiet={quiet}"
    ));
    log_line_fmt(format_args!(
        "linux: Telegram {phase}gaps us polls={polls} draw={draw} service={service} network={network} disk={disk} display={display} keyboard={keyboard} pointer={pointer} poll={poll} bridge={bridge} changes={changes} layout={layout} idle={idle}"
    ));
}


// The frame input stamp is sampled before polling the devices. The
// command boundary is the entry to KernelPort::start_window. Both use
// the BSP's calibrated clock. Units do not imply nanosecond accuracy.
static INPUT_NS: AtomicU64 = AtomicU64::new(0);

pub(super) fn input(stamp: Option<f64>) {
    INPUT_NS.store(stamp.map_or(0, |s| (s * 1_000_000_000.) as u64), Relaxed);
}

pub(crate) fn now_ns() -> u64 {
    (super::now_s() * 1_000_000_000.) as u64
}

fn since_input(end: u64) -> u64 {
    let input = INPUT_NS.load(Relaxed);
    if input == 0 { 0 } else { end.saturating_sub(input) }
}

pub(super) fn admitted(name: &str, pid: u32, request: u64) {
    let end = now_ns();
    let elapsed = since_input(end);
    log_line_fmt(format_args!(
        "desktop: admitted {name} pid={pid} request_ns={} input_ns={elapsed}",
        end.saturating_sub(request)
    ));
}

// Only the BSP enters the launcher. Every successful Telegram request
// crosses all six boundaries, even after an earlier failed attempt.
static ADMISSION: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

#[repr(usize)]
pub(crate) enum Admission {
    RequestLog,
    Session,
    Root,
    Job,
    LoadLog,
    Publish,
}

impl Admission {
    pub(crate) fn begin(self) {
        ADMISSION[self as usize].store(now_ns(), Relaxed);
    }
}

// Take adjacent differences on the same integer timestamps as request_ns.
// The optional TCP grant follows publication. All launcher writes before
// this boundary are synchronous and charged to their actual intervals.
pub(super) fn admission_parts(pid: u32, request: u64, grant: Option<u64>) {
    let end = now_ns();
    SUBMISSION.reset(request);
    let mut previous = request;
    let [identity, request_log, session, root, job, load_log] = ADMISSION.each_ref().map(|stamp| {
        let next = stamp.load(Relaxed);
        let interval = next.saturating_sub(previous);
        previous = next;
        interval
    });
    let published = grant.unwrap_or(end);
    let publish = published.saturating_sub(previous);
    let grant_log = end.saturating_sub(published);
    let record = super::telegram_log::Record::Timing {
        pid,
        request: end.saturating_sub(request),
        input: since_input(end),
        parts: [identity, request_log, session, root, job, load_log, publish, grant_log],
    };
    orbita_platform::log_record_fmt(format_args!("{record}"));
}
