//! Compact, synchronous records for the desktop launcher. Keep request and
//! load separate: an unsuccessful attempt has no PID. The test image adds
//! one record after admission. See scripts/elf_telegram.py for the wire order.
use core::fmt::{self, Display, Formatter};

pub(crate) enum Record {
    Request,
    Load { pid: u32, mapping_ms: u64, sdk_pages: u64 },
    Grant,
    #[cfg(any(feature = "test-kit", test))]
    Timing { pid: u32, request: u64, input: u64, parts: [u64; 8] },
}

impl Display for Record {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request => f.write_str("TG1 request"),
            Self::Load { pid, mapping_ms, sdk_pages } => {
                write!(f, "TG1 pid={pid} {mapping_ms} {sdk_pages}")
            }
            Self::Grant => f.write_str("TG1 TCP once"),
            #[cfg(any(feature = "test-kit", test))]
            Self::Timing { pid, request, input, parts } => {
                write!(f, "TG1 ns {pid} {request} {input}")?;
                for value in parts {
                    write!(f, " {value}")?;
                }
                Ok(())
            }
        }
    }
}


// Only the BSP handles launches, stage_frame and display completion. An AP
// can finish an older snapshot after the new surface was accepted. Keep the
// first newer submission until the next scheduler turn, even if several
// frames complete before then. A cancelled session never emits this record.
#[cfg(any(feature = "test-kit", test))]
pub(crate) mod submission {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

    pub(crate) struct Meter {
        request: AtomicU64,
        staged: AtomicU64,
        started: AtomicU64,
        submitted: AtomicU64,
    }

    impl Meter {
        pub(crate) const fn new() -> Self {
            Self {
                request: AtomicU64::new(0),
                staged: AtomicU64::new(0),
                started: AtomicU64::new(0),
                submitted: AtomicU64::new(0),
            }
        }

        // Only a successful direct launch has a request timestamp. Reset
        // even for a terminal job, so it cannot inherit an abandoned one.
        pub(crate) fn reset(&self, request: u64) {
            self.request.store(request, Relaxed);
            self.staged.store(0, Relaxed);
            self.started.store(0, Relaxed);
            self.submitted.store(0, Relaxed);
        }

        pub(crate) fn accept(&self, at: u64) {
            let request = self.request.load(Relaxed);
            if request != 0 && at >= request && self.staged.load(Relaxed) == 0 {
                self.staged.store(at, Relaxed);
            }
        }

        pub(crate) fn present(&self, scene: f64, done: f64) {
            let stage = self.staged.load(Relaxed);
            if stage == 0 || self.submitted.load(Relaxed) != 0 {
                return;
            }
            if !(scene.is_finite() && done.is_finite() && done >= scene) {
                return;
            }
            let start = (scene * 1e9) as u64;
            let end = (done * 1e9) as u64;
            if start > stage && end != u64::MAX {
                self.started.store(start, Relaxed);
                self.submitted.store(end, Relaxed);
            }
        }

        pub(crate) fn take(&self) -> Option<Intervals> {
            let end = self.submitted.load(Relaxed);
            if end == 0 {
                return None;
            }
            let start = self.started.load(Relaxed);
            let stage = self.staged.load(Relaxed);
            let request = self.request.load(Relaxed);
            self.reset(0);
            Some(Intervals {
                to_surface: stage - request,
                wait_scene: start - stage,
                scene: end - start,
                total: end - request,
            })
        }
    }

    pub(crate) struct Intervals {
        to_surface: u64,
        wait_scene: u64,
        scene: u64,
        total: u64,
    }

    impl super::Display for Intervals {
        fn fmt(&self, f: &mut super::Formatter<'_>) -> super::fmt::Result {
            write!(
                f,
                "linux: Telegram submit ns to_surface={} wait_scene={} scene={} total={}",
                self.to_surface, self.wait_scene, self.scene, self.total
            )
        }
    }
}

#[cfg(test)]
mod submission_tests {
    use super::alloc::string::ToString;
    use super::submission::Meter;

    #[test]
    fn scene_before_buffer_and_later_completions_do_not_replace_the_first_update() {
        let meter = Meter::new();
        meter.reset(1_000_000_000);
        meter.present(1.25, 1.5);
        assert!(meter.take().is_none());
        meter.accept(1_500_000_000);
        meter.accept(2_000_000_000);
        for (start, end) in [
            (1.25, 1.75),
            (1.50, 1.60),
            (1.75, 1.50),
            (1.75, f64::NAN),
            (f64::INFINITY, f64::INFINITY),
            (1e12, 1e13),
        ] {
            meter.present(start, end);
            assert!(meter.take().is_none());
        }
        meter.present(1.75, 1.875);
        meter.present(2., 3.);
        assert_eq!(
            meter.take().unwrap().to_string(),
            "linux: Telegram submit ns to_surface=500000000 wait_scene=250000000 scene=125000000 total=875000000"
        );
        assert!(meter.take().is_none());
    }

    #[test]
    fn abandoned_snapshot_and_shell_launch_do_not_publish_a_desktop_sample() {
        let meter = Meter::new();
        meter.reset(1);
        meter.accept(2);
        meter.present(1., 2.);
        meter.reset(0);
        meter.accept(42);
        meter.present(4., 5.);
        assert!(meter.take().is_none());
        meter.reset(3_000_000_000);
        meter.accept(2_000_000_000);
        meter.present(4., 5.);
        assert!(meter.take().is_none());
    }
}

// Capture only the fixed set of first-frame diagnostics. No application
// strings, pointers, window handles or borrows survive the scheduling turn.
#[cfg(any(feature = "test-kit", test))]
extern crate alloc;

#[cfg(any(feature = "test-kit", test))]
#[derive(Default)]
pub(crate) struct FirstReport {
    after: Option<f64>,
    text: alloc::string::String,
}

#[cfg(any(feature = "test-kit", test))]
impl FirstReport {
    pub(crate) fn begin(accepted: f64) -> Self {
        // Reserve once for the usual 22 lines. Extra TCP and error records
        // may grow the buffer and are never truncated.
        Self { after: Some(accepted), text: alloc::string::String::with_capacity(4096) }
    }

    pub(crate) fn line(&mut self, args: fmt::Arguments<'_>) {
        use core::fmt::Write;
        self.text.write_fmt(args).expect("format Telegram diagnostics");
        self.text.push('\n');
    }

    pub(crate) fn pending(&self) -> bool {
        self.after.is_some()
    }

    // A late AP completion can still contain the old launch scene. A
    // coalesced recording newer than our first surface qualifies as well.
    pub(crate) fn presented(&mut self, started: f64, emit: impl FnMut(&str)) {
        if self.after.is_some_and(|accepted| started > accepted && started.is_finite()) {
            self.flush(emit);
        }
    }

    pub(crate) fn flush(&mut self, emit: impl FnMut(&str)) {
        if self.after.take().is_some() {
            core::mem::take(&mut self.text).lines().for_each(emit);
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::{FirstReport, Record};
    use alloc::string::ToString;

    #[test]
    fn small_launch_records_fit_individual_fifos_including_crlf() {
        let load = Record::Load { pid: 99, mapping_ms: 0, sdk_pages: 0 };
        for (record, expected) in [
            (Record::Request, "TG1 request"),
            (load, "TG1 pid=99 0 0"),
            (Record::Grant, "TG1 TCP once"),
        ] {
            assert_eq!(record.to_string(), expected);
            assert!(expected.len() + 2 <= 16);
        }
    }

    #[test]
    fn retain_full_width_numeric_fields_and_every_measured_interval() {
        let load = Record::Load { pid: u32::MAX, mapping_ms: u64::MAX, sdk_pages: 4096 };
        assert_eq!(load.to_string(), "TG1 pid=4294967295 18446744073709551615 4096");
        let timing = Record::Timing {
            pid: 8, request: 2300, input: 30001, parts: [10, 600, 100, 300, 150, 1092, 48, 0],
        };
        assert_eq!(timing.to_string(), "TG1 ns 8 2300 30001 10 600 100 300 150 1092 48 0");
    }

    #[test]
    fn first_report_keeps_original_snapshot_until_a_newer_recording_is_displayed() {
        let mut report = FirstReport::begin(7.5);
        let mut frames = 1;
        report.line(format_args!("first frames={frames}"));
        report.line(format_args!("runtime us first enter={}", u64::MAX));
        frames += 1;
        for old in [0., 7., 7.5, f64::NAN, f64::INFINITY] {
            report.presented(old, |_| panic!("stale frame"));
        }
        assert!(report.pending());
        let mut lines = alloc::vec::Vec::new();
        report.presented(8., |line| lines.push(line.to_string()));
        assert_eq!(frames, 2);
        assert_eq!(lines, ["first frames=1", "runtime us first enter=18446744073709551615"]);
        assert!(!report.pending());
        report.presented(9., |_| panic!("duplicate profile"));
        report.flush(|_| panic!("duplicate profile at shutdown"));
    }

    #[test]
    fn early_stop_drains_the_first_report_once_without_claiming_presentation() {
        let mut report = FirstReport::begin(3.);
        report.line(format_args!("first"));
        let mut lines = alloc::vec::Vec::new();
        report.flush(|line| lines.push(line.to_string()));
        lines.push("stop".to_string());
        report.presented(4., |_| panic!("stopped session"));
        assert_eq!(lines, ["first", "stop"]);
    }
}
