//! Per-launch USB timings. Observe the actual live owner, never a global
//! "last launch". No file, argument, frame or app-controlled text is retained.
mod timing;
#[cfg(feature = "desktop-usb-work")]
mod work;

use super::{Session, Source, file::Window};
use crate::abi::foreign::source::micros;
pub(super) use timing::Timing;

impl Window {
    fn timeline(&mut self) -> Option<&mut Timing> {
        match self {
            Self::Source { profile, .. } => profile.as_deref_mut(),
            _ => None,
        }
    }

    pub(super) fn profile_checked(&mut self, start: u64) {
        if let Some(t) = self.timeline() {
            t.checking(start);
            t.opening(micros());
        }
    }

    pub(super) fn profile_mapped(&mut self) {
        if let Some(t) = self.timeline() {
            t.mapped(micros());
        }
    }
}

impl Source {
    fn timeline(&mut self) -> Option<&mut Timing> {
        match self {
            Self::Window(window, ..) => window.timeline(),
            _ => None,
        }
    }

    // Sample only the current private owner between ordinary turns.
    // Keep the diagnostics off the main scheduler stack and outside
    // the timed interval in advance_canvas. No keys or user strings.
    #[cfg(feature = "desktop-usb-key-proof")]
    #[inline(never)]
    pub(super) fn profile_loading(&mut self, pid: u32, app: &super::ParkedDesktop) {
        let Some(turns) = self.timeline().and_then(|t| t.startup_sample(pid)) else { return };
        let s = app.statistics();
        let [_, _, _, read, mapped] = app.resource_counts();
        // Sample system-wide memory counters in constant time.
        let heap = crate::ALLOCATOR.stats();
        let (_, used_frames) = orbita_mm::persistent_frame_stats();
        #[cfg(feature = "desktop-usb-origin")]
        let activity = app.startup_activity();
        #[cfg(not(feature = "desktop-usb-origin"))]
        let activity = "";
        orbita_platform::log_record_fmt(format_args!(
            "usb-loading: pid={pid} turns={turns} calls={} timers={} unsupported={} children={} clients={} protocol={} commits={} read={read} mapped={mapped} phase={} free_bytes={} free_blocks={} used_frames={used_frames}{activity}",
            s.syscalls, s.timers, s.unsupported, s.child_faults, s.clients, s.protocol_errors, s.commits,
            app.startup_phase(), heap.free_bytes, heap.free_blocks,
        ));
    }

    pub(super) fn profile_turn(&mut self, start: Option<u64>) {
        if let Some(start) = start
            && let Some(t) = self.timeline()
        {
            t.turn(start, micros());
        }
    }

    pub(super) fn profile_begin(&mut self) -> Option<u64> {
        self.timeline().map(|_| micros())
    }

    pub(super) fn profile_accepted(&mut self) {
        if let Some(t) = self.timeline() {
            t.accepted(micros());
        }
    }
}

impl Session {
    #[cfg(feature = "desktop-usb-outcome")]
    pub(super) fn profile_completed(&self, error: bool) {
        let (Some(pid), Some(app)) = (self.presented_owner, self.app.as_ref()) else {
            return;
        };
        let s = app.statistics();
        let report = |suffix: core::fmt::Arguments<'_>| {
            orbita_platform::log_record_fmt(format_args!(
                "usb-wait: pid={pid} error={} children={} protocol={} {}{suffix}",
                u8::from(error), s.child_faults, s.protocol_errors, app.wait_outcome(),
            ));
        };
        #[cfg(feature = "desktop-usb-child-proof")]
        if let Some([interface, method, reason]) = s.first_rejection {
            report(format_args!(" reject={interface}/{method}/{reason}"));
        } else {
            report(format_args!(""));
        }
        #[cfg(not(feature = "desktop-usb-child-proof"))]
        report(format_args!(""));
        // Only the diagnostic build observes a failure after presentation.
        // Keep it separate from a rejected launch and from normal user close.
        #[cfg(feature = "desktop-usb-child-proof")]
        if error {
            self.profile_stop(pid, true, "usb-window-stop:");
        }
    }

    #[cfg(feature = "desktop-usb-outcome")]
    pub(super) fn profile_failed(&self, error: bool) {
        let Source::Window(Window::Source { profile: Some(t), .. }, ..) = &self.source else {
            return;
        };
        let Some(pid) = t.failed_owner() else { return };
        if self.frames != 0 {
            return;
        }
        self.profile_stop(pid, error, "usb-failure:");
    }

    #[cfg(feature = "desktop-usb-outcome")]
    fn profile_stop(&self, pid: u32, error: bool, tag: &'static str) {
        let Some(app) = self.app.as_ref() else { return };
        let s = app.statistics();
        let [opened, used, opens, read, mapped] = app.resource_counts();
        // A closed numeric schema. Do not send diagnostic(), the error
        // string, registers or any client-provided paths to the serial port.
        orbita_platform::log_record_fmt(format_args!(
            "{tag} pid={pid} error={} calls={} unsupported={} children={} clients={} protocol={} commits={} opened={opened} used={used} opens={opens} read={read} mapped={mapped} {}",
            u8::from(error), s.syscalls, s.unsupported, s.child_faults, s.clients,
            s.protocol_errors, s.commits, app.launch_outcome(),
        ));
        if self.frames == 0 && let Some(history) = app.child_outcome() {
            orbita_platform::log_record_fmt(format_args!("usb-child: pid={pid} {history}"));
        }
        #[cfg(all(feature = "desktop-usb-widget", feature = "desktop-usb-child-proof"))]
        if error && self.presented_owner == Some(pid)
            && let Some([[a, b, c], [d, e, f]]) = app.widget_maps()
            && let Some([[r, p], [cr, cp]]) = app.widget_reads()
        {
            orbita_platform::log_record_fmt(format_args!(
                "usb-widget-map: pid={pid} primary={a}/{b}/{c} children={d}/{e}/{f} reads={r}/{p}/{cr}/{cp}"
            ));
        }
    }

    pub(in crate::abi::background) fn profile_queued(&mut self, pid: u32) {
        if let Some(t) = self.source.timeline() {
            t.queued(pid, micros());
        }
    }

    /// Only after NativeView accepts a real frame of the same owner. This
    /// point precedes desktop composition, scanout and external observation.
    pub(in crate::abi::background) fn profile_presented(&mut self, owner: u32) {
        let Source::Window(Window::Source { profile, .. }, ..) = &mut self.source else {
            return;
        };
        if let Some(mut t) = profile.take()
            && let Some(receipt) = t.presented(owner, self.frames, micros())
        {
            #[cfg(feature = "desktop-usb-outcome")]
            {
                self.presented_owner = Some(owner);
            }
            orbita_platform::log_record_fmt(format_args!("{receipt}"));
            #[cfg(feature = "desktop-usb-resource-stats")]
            if let Some(app) = self.app.as_ref()
                && let Some(report) = app.resource_stats()
            {
                orbita_platform::log_record_fmt(format_args!("usb-resource: pid={owner} {report}"));
            }
            #[cfg(feature = "desktop-usb-reuse-stats")]
            if let Some(app) = self.app.as_ref()
                && let Some(report) = app.reuse_stats()
            {
                orbita_platform::log_record_fmt(format_args!("usb-reuse: pid={owner} {report}"));
            }
            #[cfg(feature = "desktop-source-reader-root")]
            if let Some(pid) = t.private_reader {
                orbita_platform::log_record_fmt(format_args!(
                    "usb-reader: pid={owner} reader_pid={pid} tables={}",
                    orbita_mm::paging::DirectRoot::TABLE_COUNT,
                ));
            }
            #[cfg(feature = "desktop-usb-work")]
            t.emit_work(owner);
        }
    }
}
