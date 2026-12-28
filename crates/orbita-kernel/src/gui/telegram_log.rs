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
