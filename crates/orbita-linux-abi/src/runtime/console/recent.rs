//! Attribute only bytes that actually reached the window's original stderr
//! description. No descriptor lookup, syscall argument or extra text buffer.
use super::{Capture, WINDOW_TAIL};
use crate::prelude::*;
use core::fmt::Write;

mod record;

#[derive(Default)]
pub(super) struct Recent {
    pending: usize,
    joined: bool,
    latest: bool,
    last: Option<Writer>,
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
    pub(in crate::runtime) fn begin_call(&mut self) {
        if self.window && !self.before_trap {
            // A failed or filtered call also breaks adjacency. Calls answered
            // inside a kernel entry never reach the recorded dispatch history.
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
        let len = core::mem::take(&mut r.pending);
        if len != 0 && matches!(nr, 1 | 20) && result == Ok(len as u64) {
            r.last = Some(Writer {
                pid,
                tid,
                vector: nr == 20,
                len,
                joined: r.joined,
            });
            r.latest = true;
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
