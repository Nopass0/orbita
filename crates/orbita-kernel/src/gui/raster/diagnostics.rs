//! Ordered serial diagnostics outside the foreground raster path.

use super::{Pipeline, RasterStats};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::gfx::timing::{FrameReport, ReportQueue, SelectionDelay};
use spin::Mutex;

// Logging one diagnostic interval on a virtual serial port can take
// several frame budgets. Hand off the compact immutable numbers only.
// The callback neither owns the display nor borrows renderer state.
struct Report {
    frame: FrameReport,
    gpu: bool,
    fps: f32,
    ui_ms: f32,
    guest_ms: f32,
    stats: RasterStats,
    phases: Option<([f64; 6], [f64; 6])>,
}

enum Event {
    Interval(Report),
    Desktop(alloc::string::String),
    Appearance(orbita_abi::appearance::Snapshot),
    Selection(&'static str, &'static str, bool, SelectionDelay),
}

impl Event {
    fn write(self) {
        match self {
            Self::Interval(report) => report.write(),
            Self::Desktop(line) => orbita_platform::log_line_fmt(format_args!("{line}")),
            Self::Appearance(change) => crate::appearance::log(change),
            Self::Selection(kind, value, changed, delay) => orbita_std::println!(
                "Orbita OS: gui change kind={} value={} changed={} prepare_ms={:.2} display_ms={:.2} total_ms={:.2}",
                kind,
                value,
                changed,
                delay.prepare_ms,
                delay.display_ms,
                delay.total_ms
            ),
        }
    }
}

static QUEUE: Mutex<ReportQueue<Event>> = Mutex::new(ReportQueue::new());
static WRITER: Mutex<()> = Mutex::new(());

fn drain() {
    // The writer lock matters only on an exceptional synchronous fallback.
    // Never hold the producer queue while polling the serial port.
    let _writer = WRITER.lock();
    loop {
        let next = QUEUE.lock().take_next();
        let Some(event) = next else {
            return;
        };
        event.write();
    }
}

fn emit(event: Event, asynchronous: bool) {
    if !asynchronous || smp_ap::online_workers() < 2 {
        event.write();
        return;
    }
    let result = QUEUE.lock().submit(event, || smp_ap::submit_to(1, drain));
    if let Err(event) = result {
        // Only the BSP submits. Flush earlier events first if either queue
        // is full, retaining ordering and every marker even under pressure.
        drain();
        event.write();
    }
}

/// Preserve the exact application marker without borrowing the window or
/// retaining the job queue lock while the UART transmits each character.
pub(crate) fn log_desktop(line: core::fmt::Arguments<'_>) {
    if smp_ap::online_workers() < 2 {
        orbita_platform::log_line_fmt(line);
    } else {
        emit(Event::Desktop(alloc::fmt::format(line)), true);
    }
}

pub(super) fn log_selection(
    kind: &'static str,
    value: &'static str,
    changed: bool,
    delay: SelectionDelay,
) {
    emit(Event::Selection(kind, value, changed, delay), true);
}

pub(crate) fn log_appearance(change: orbita_abi::appearance::Snapshot) {
    emit(Event::Appearance(change), true);
}

pub(crate) fn report(
    pipeline: Option<&mut Pipeline>,
    frame: FrameReport,
    gpu: bool,
    fps: f32,
    ui_ms: f32,
    guest_ms: f32,
) {
    let asynchronous = pipeline.is_some();
    let (stats, phases) = pipeline.map_or_else(Default::default, |p| {
        (core::mem::take(&mut p.stats), p.timings.take())
    });
    emit(
        Event::Interval(Report {
            frame,
            gpu,
            fps,
            ui_ms,
            guest_ms,
            stats,
            phases,
        }),
        asynchronous,
    );
}

impl Report {
    fn write(self) {
        let f = self.frame;
        orbita_std::println!(
            "Orbita OS: gui budget presented={} per_s={:.1} over_60hz={} max_ms={:.2} gap_samples={} gap_p95_ms={:.2} gaps_over_60hz={} max_gap_ms={:.2} frames_over_two={} frames_over_three={} gaps_over_two={} input_batches={} inputs_over_one={} inputs_over_two={} max_input_ms={:.2} coalesced={} boundary_ms={:.2} boundary_late={}",
            f.presented,
            f.per_second,
            f.over_60hz,
            f.max_ms,
            f.gap.0,
            f.gap.1,
            f.gaps_over_60hz,
            f.max_gap_ms,
            f.tails.frames_over_two,
            f.tails.frames_over_three,
            f.tails.gaps_over_two,
            f.tails.input_batches,
            f.tails.inputs_over_one,
            f.tails.inputs_over_two,
            f.tails.max_input_ms,
            f.tails.coalesced,
            f.boundary_gap * 1000.,
            u8::from(f.boundary_gap > 1. / 60.)
        );
        orbita_std::println!(
            "Orbita OS: gui stats updates_per_s={:.0} ui_ms={:.2} guest_render_ms={:.2}",
            self.fps,
            self.ui_ms,
            self.guest_ms
        );
        orbita_std::println!(
            "Orbita OS: gui timings backend={} frame_samples={} frame_p95_ms={:.2} input_samples={} input_p95_ms={:.2}",
            if self.gpu { "virgl-submit" } else { "gop" },
            f.frame.0,
            f.frame.1,
            f.input.0,
            f.input.1
        );
        let stats = self.stats;
        if stats.frames != 0 {
            orbita_std::println!(
                "Orbita OS: gui raster frames={} parallel={} window_hits={} window_misses={} pixels_avg={} pixels_max={} cursor_only={} exchanges={} full_exchanges={} preview_checks={} preview_jobs={} preview_free_kib={} exchange_pixels_avg={} layer_exchanges={} shared_rows={} delayed_help={}",
                stats.frames,
                stats.parallel,
                stats.hits,
                stats.misses,
                stats.pixels / stats.frames,
                stats.peak,
                stats.pointer_only,
                stats.exchanges,
                stats.full_exchanges,
                stats.preview_checks,
                stats.preview_jobs,
                stats.preview_free_kib,
                stats
                    .exchange_pixels
                    .checked_div(stats.exchanges)
                    .unwrap_or(0),
                stats.layer_exchanges,
                stats.shared_rows,
                stats.delayed_help
            );
        }
        if let Some((p95, worst)) = self.phases {
            for (kind, [ui, pending, queue, raster, wait, gop]) in
                [("p95", p95), ("slowest", worst)]
            {
                orbita_std::println!(
                    "Orbita OS: gui phases {} ui_ms={:.2} pending_ms={:.2} queue_ms={:.2} raster_ms={:.2} wait_ms={:.2} gop_ms={:.2}",
                    kind,
                    ui,
                    pending,
                    queue,
                    raster,
                    wait,
                    gop
                );
            }
        }
    }
}
