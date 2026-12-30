//! A successful helper exit says nothing about the next program. Keep
//! metadata from the first primary exec after the consumed wait. Never
//! read the candidate, probe another path or grant execution here.
use core::fmt;
#[cfg(not(target_os = "orbita"))]
use super::Family;

#[derive(Default)]
pub(super) struct Next {
    calls: u16,
    api: u8,
    first: u8,
    last: u8,
    kind: u8,
    mib: u16,
    mode: u8,
    probes: u16,
    failed: u16,
    lookup: u8,
    error: u8,
}

fn errno(result: Option<i32>) -> u8 {
    match result {
        None => 0,
        Some(n @ 1..=133) => n as u8,
        Some(_) => 255,
    }
}

impl Next {
    pub(super) fn observe(&mut self, nr: u64, result: Option<i32>) {
        if matches!(nr, 59 | 322) {
            self.last = errno(result);
            if self.calls == 0 {
                self.api = if nr == 59 { 1 } else { 2 };
                self.first = self.last;
            }
            self.calls = self.calls.saturating_add(1);
            return;
        }
        // Once the launcher attempts replacement, later lookups can
        // belong to cleanup or a different image.
        if self.calls != 0 {
            return;
        }
        let lookup = match nr {
            2 | 257 | 437 => 1,
            4..=6 | 262 | 332 => 2,
            21 | 269 | 439 => 3,
            89 | 267 => 4,
            80 | 81 => 5,
            _ => return,
        };
        self.probes = self.probes.saturating_add(1);
        if result.is_some() {
            self.failed = self.failed.saturating_add(1);
            self.lookup = lookup;
            self.error = errno(result);
        }
    }
}

#[cfg(not(target_os = "orbita"))]
impl Family {
    pub(in crate::runtime) fn next_target(&mut self, fs: &crate::store::Store, key: &str, tool: bool) {
        if self.pid() != 1 || !self.receipt.after_helper() || self.receipt.next.calls != 0 {
            return;
        }
        let next = &mut self.receipt.next;
        // This is the existing source_exec_paths result. Classifying a
        // name as a tool or current image does not prove its authority.
        next.kind = if tool {
            1
        } else if fs.links.get("/proc/self/exe").is_some_and(|s| s == key) {
            2
        } else if fs.data_file(key) {
            3
        } else if fs.block(key).is_some() {
            4
        } else if fs.files.contains_key(key) {
            5
        } else if fs.pending.files.contains_key(key) {
            6
        } else if fs.dirs.contains(key) {
            7
        } else {
            8
        };
        next.mib = fs.file_len(key).unwrap_or(0).div_ceil(1 << 20).min(u16::MAX as usize) as u16;
        next.mode = fs.modes.get(key).map_or(0, |mode| 1 + u8::from(mode & 0o111 != 0));
    }
}

impl fmt::Display for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.calls == 0 && self.probes == 0 {
            return Ok(());
        }
        let (kind, mib, mode) = if self.calls == 0 { (0, 0, 0) } else { (self.kind, self.mib, self.mode) };
        write!(f, " next={}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}", self.calls, self.api,
            self.first, self.last, kind, mib, mode, self.probes, self.failed, self.lookup, self.error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn primary_probes_stop_at_the_first_replacement_and_never_emit_registers() {
        let mut n = Next::default();
        n.observe(u64::MAX, Some(49177));
        assert_eq!(n.to_string(), "");
        n.observe(262, None);
        n.observe(21, Some(13));
        assert_eq!(n.to_string(), " next=0/0/0/0/0/0/0/2/1/3/13");
        n.observe(322, Some(38));
        n.observe(89, Some(2));
        n.observe(59, Some(49177));
        assert_eq!(n.to_string(), " next=2/2/38/255/0/0/0/2/1/3/13");
    }
}
