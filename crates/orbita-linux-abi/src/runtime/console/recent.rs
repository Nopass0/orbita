//! Attribute only bytes that actually reached the window's original stderr
//! description. No descriptor lookup, syscall argument or extra text buffer.
use super::{Capture, WINDOW_TAIL};
use crate::prelude::*;
use core::fmt::Write;

mod record;
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
mod startup;

#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
const REASONS: &[&str] = &[
    "Missing", "Gone", "NotDirectory", "Denied", "Forbidden", "Invalid", "Descriptor",
    "FileLimit", "Storage", "Allocation", "Unsupported", "Refused", "Reset", "Pipe",
    "Retry", "Connect", "Timeout", "Check", "Other",
];

#[derive(Default)]
pub(super) struct Recent {
    pending: usize,
    joined: bool,
    latest: bool,
    last: Option<Writer>,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    // Only the writer and an extent in the existing bounded stderr tail.
    partial: Option<(u64, usize)>,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    details: [u32; 2],
}

struct Writer {
    pid: u64,
    tid: u64,
    vector: bool,
    len: usize,
    joined: bool,
}

impl Recent {
    // Called once for each actual piece of a write/writev on Channel::Error.
    // An untracked writer invalidates the previous attribution as well.
    pub(super) fn accept(&mut self, len: usize, previous: Option<u8>) {
        if len == 0 {
            return;
        }
        self.last = None;
        if self.pending == 0 {
            self.joined = previous.is_some_and(|b| b != b'\n');
        }
        self.pending = self.pending.saturating_add(len);
    }
}

impl Capture {
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) fn observe_console(&mut self, data: &[u8]) {
        if self.startup_messages.is_some() && !self.before_trap {
            self.plain.accept(data);
        }
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) fn console_counts(&self) -> [u32; 6] {
        let [writes, lines, topics] = self.plain.totals;
        let [reasons, categories] = self.recent.details;
        [reasons, categories, u32::from(self.plain.ignored), writes, lines, topics]
    }

    pub(in crate::runtime) fn begin_call(&mut self) {
        if self.window && !self.before_trap {
            // A failed or filtered call also breaks adjacency. Calls answered
            // inside a kernel entry never reach the recorded dispatch history.
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            if self.recent.pending != 0 {
                self.recent.partial = None;
            }
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            if self.startup_messages.is_some() {
                self.plain.begin();
            }
            self.recent.pending = 0;
            self.recent.latest = false;
        }
    }

    pub(in crate::runtime) fn finish_write(
        &mut self,
        pid: u64,
        tid: u64,
        nr: u64,
        result: Result<u64, i32>,
    ) {
        if !self.window || self.before_trap {
            return;
        }
        let r = &mut self.recent;
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
        if self.startup_messages.is_some() {
            self.plain.finish(pid, nr, result);
        }
        let len = core::mem::take(&mut r.pending);
        let exact = len != 0 && matches!(nr, 1 | 20) && result == Ok(len as u64);
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
        if (len != 0 && (!exact || pid != 1)) || result.is_err() {
            r.partial = None;
        }
        if exact {
            r.last = Some(Writer {
                pid,
                tid,
                vector: nr == 20,
                len,
                joined: r.joined,
            });
            r.latest = true;
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            if pid == 1 && let Some(totals) = &mut self.startup_messages {
                startup::accept(totals, &mut r.details, &mut r.partial, tid, &self.err, len, r.joined);
            }
        }
    }

    // Only the most recent completed stderr write by this exact task.
    // Never infer anything from a sibling, a fragment or older output.
    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    pub(in crate::runtime) fn failure_codes(&self, pid: u64, tid: u64) -> [u8; 4] {
        let Some(w) = &self.recent.last else { return [0; 4] };
        if !self.window || self.before_trap || !self.recent.latest || w.pid != pid
            || w.tid != tid || w.joined || w.len > WINDOW_TAIL || w.len > self.err.len()
        {
            return [0; 4];
        }
        let data = &self.err[self.err.len() - w.len..];
        if !data.ends_with(b"\n") { return [0; 4]; }
        let record::Tag::Log(level, domain, reason) = record::classify(data, false, false) else {
            return [0; 4];
        };
        // Positions are part of the numeric launch receipt. Unknown labels
        // do not expand the vocabulary and suppress the entire record.
        let code = |word: &str, allowed: &[&str]| {
            allowed.iter().position(|&value| value == word).map(|i| i as u8 + 1)
        };
        let level = code(level, &["Fatal", "Error", "Warning", "Info"]);
        let domain = code(domain, &[
            "Process", "Thread", "Sandbox", "Dbus", "Ipc", "Memory", "Files", "Graphics",
            "Renderer", "Network", "V8", "Wayland", "Base", "Browser", "Component", "Media",
            "Service", "Ui", "Other",
        ]);
        let reason = code(reason, REASONS);
        match (level, domain, reason) {
            (Some(l), Some(d), Some(r)) => {
                let topic = match l {
                    1 => record::fatal_topic(data),
                    2 => record::error_topic(data),
                    _ => 0,
                };
                [l, d, r, topic]
            }
            _ => [0; 4],
        }
    }

    pub(in crate::runtime) fn append_last_write(&self, out: &mut String, pid: u64, tid: u64) {
        if !self.before_trap {
            return;
        }
        let Some(w) = &self.recent.last else { return };
        let writer = if w.pid != pid {
            "Process"
        } else if w.tid != tid {
            "Sibling"
        } else if self.recent.latest {
            "Latest"
        } else {
            "Earlier"
        };
        let op = if w.vector { "Writev" } else { "Write" };
        // Never let a prior line, another writer, or the crash handler
        // supply part of the message being classified.
        let kept = w.len.min(WINDOW_TAIL);
        let Some(start) = self.err.len().checked_sub(kept) else {
            return;
        };
        let tag = record::classify(&self.err[start..], w.len > kept, w.joined);
        let _ = write!(out, " last_write={writer}/{op}/{tag}");
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "source-outcome", not(feature = "tools")))]
#[test]
fn failure_codes_require_a_complete_latest_write_from_the_stopped_task() {
    use crate::runtime::console::Channel;
    let wire = b"[FATAL:mojo/channel_posix.cc(49177)] private-id-49177 Broken pipe (32)\n";
    let mut c = Capture { window: true, ..Capture::default() };
    c.begin_call();
    let out = c.write(Channel::Error, wire);
    c.finish_write(19, 31, 20, out);
    assert_eq!(c.failure_codes(19, 31), [1, 5, 14, 0]);
    assert_eq!(c.failure_codes(19, 99), [0; 4]);
    assert_eq!(c.failure_codes(99, 31), [0; 4]);
    c.begin_call();
    assert_eq!(c.failure_codes(19, 31), [0; 4]);
    for bytes in [&wire[..wire.len()-1], &wire[..], b"private-id-49177\n", b"\xff\n"] {
        c.begin_call();
        let out = c.write(Channel::Error, bytes);
        c.finish_write(19, 31, 1, out);
        assert_eq!(c.failure_codes(19, 31), [0; 4]);
    }
    c.begin_call();
    let out = c.write(Channel::Output, wire);
    c.finish_write(19, 31, 1, out);
    assert_eq!(c.failure_codes(19, 31), [0; 4]);

    c.begin_call();
    let out = c.write(Channel::Error, b"[ERROR:private.cc(1)] module: invalid ORBIMG library\n");
    c.finish_write(19, 31, 1, out);
    assert_eq!(c.failure_codes(19, 31), [2, 19, 19, 32]);
    assert_eq!(c.failure_codes(19, 32), [0; 4]);
    c.begin_call();
    assert_eq!(c.failure_codes(19, 31), [0; 4]);
}
