//! Reader and early command diagnostics remain local until the process
//! stops. Only a requested, completed command hands off to the GUI queue.

use core::fmt;

#[cfg(feature = "test-source-return")]
#[derive(Default)]
enum Destination {
    #[default]
    Immediate,
    Requested,
    Terminal,
}

#[derive(Default)]
pub(crate) struct LaunchRecords {
    #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
    pub(crate) private_reader: Option<u32>,
    #[cfg(not(feature = "test-v2-buffers-profile"))]
    early: orbita_platform::DeferredRecords<384>,
    // A single bounded reader record must not force synchronous serial I/O.
    #[cfg(all(feature = "test-v2-buffers-profile", not(feature = "test-source-leaves-profile")))]
    early: orbita_platform::DeferredRecords<512>,
    #[cfg(feature = "test-source-leaves-profile")]
    early: orbita_platform::DeferredRecords<640>,
    #[cfg(feature = "test-source-return")]
    destination: Destination,
}

impl LaunchRecords {
    #[cfg(feature = "test-source-return")]
    pub(crate) fn request_terminal(&mut self) {
        self.destination = Destination::Requested;
    }

    #[cfg(feature = "test-source-return")]
    pub(super) fn after_exit(&mut self) {
        if matches!(self.destination, Destination::Requested) {
            self.destination = Destination::Terminal;
        }
    }

    pub(crate) fn is_deferred(&self) -> bool {
        #[cfg(feature = "test-source-return")]
        return matches!(self.destination, Destination::Terminal);
        #[cfg(not(feature = "test-source-return"))]
        false
    }

    pub(super) fn flush(&mut self) {
        #[cfg(feature = "test-source-return")]
        if self.is_deferred() {
            self.early.flush_to(orbita_platform::terminal_record_fmt);
            return;
        }
        self.early.flush();
    }

    #[cfg(feature = "test-source-plan")]
    pub(super) fn summary(&self, args: fmt::Arguments<'_>) {
        #[cfg(feature = "test-source-return")]
        if self.is_deferred() {
            orbita_platform::terminal_record_fmt(args);
            return;
        }
        orbita_platform::log_record_fmt(args);
    }
}

pub(super) fn console_line(_records: Option<&LaunchRecords>, args: fmt::Arguments<'_>) {
    #[cfg(feature = "test-source-return")]
    if _records.is_some_and(LaunchRecords::is_deferred) {
        orbita_platform::terminal_record_fmt(args);
        return;
    }
    orbita_platform::log_line_fmt(args);
}

pub(super) fn launch_record(records: Option<&mut LaunchRecords>, args: fmt::Arguments<'_>) {
    if let Some(records) = records {
        if records.is_deferred() {
            console_line(Some(records), args);
        } else {
            records.early.push(args);
        }
    } else {
        orbita_platform::log_line_fmt(args);
    }
}
