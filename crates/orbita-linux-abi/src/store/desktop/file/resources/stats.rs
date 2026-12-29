//! Account for delivered mmap inputs within a single admitted family.
//! The existing reader is per file and survives fork and re-exec. No
//! identifiers, offsets, bytes, clocks or additional source queries.
use super::{Bound, Data};
use core::fmt;

#[derive(Clone, Copy, Default)]
pub(super) struct Maps {
    first: u64,
    first_bytes: u64,
    repeat: u64,
    repeat_bytes: u64,
    partial: u64,
    partial_bytes: u64,
    first_io: u64,
    repeat_io: u64,
}

impl Data {
    /// The range was already checked against the file. A nonempty range
    /// of its exact length necessarily starts at zero. I/O excludes the
    /// header served at open, alignment, metadata and sector padding.
    pub(super) fn mapping(&self, bytes: usize, io: usize) {
        let mut maps = self.maps.get();
        if bytes != self.file.len() {
            maps.partial = maps.partial.saturating_add(1);
            maps.partial_bytes = maps.partial_bytes.saturating_add(bytes as u64);
        } else if maps.first == 0 {
            maps.first = 1;
            maps.first_bytes = bytes as u64;
            maps.first_io = io as u64;
        } else {
            maps.repeat = maps.repeat.saturating_add(1);
            maps.repeat_bytes = maps.repeat_bytes.saturating_add(bytes as u64);
            maps.repeat_io = maps.repeat_io.saturating_add(io as u64);
        }
        self.maps.set(maps);
    }
}

struct Snapshot([u64; 5], Maps);

impl Bound {
    pub(crate) fn stats(&self) -> impl fmt::Display {
        let mut sum = Maps::default();
        for reader in &self.readers {
            let m = reader.maps.get();
            sum.first += m.first;
            sum.first_bytes += m.first_bytes;
            sum.first_io += m.first_io;
            sum.repeat = sum.repeat.saturating_add(m.repeat);
            sum.repeat_bytes = sum.repeat_bytes.saturating_add(m.repeat_bytes);
            sum.repeat_io = sum.repeat_io.saturating_add(m.repeat_io);
            sum.partial = sum.partial.saturating_add(m.partial);
            sum.partial_bytes = sum.partial_bytes.saturating_add(m.partial_bytes);
        }
        Snapshot(self.counts(), sum)
    }
}

impl fmt::Display for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [opened, used, opens, read, mapped] = self.0;
        let m = self.1;
        write!(f, concat!(
            "opened={} used={} opens={} read={} mapped={} first={} first_bytes={}",
            " repeat={} repeat_bytes={} partial={} partial_bytes={} first_io={} repeat_io={}"
        ), opened, used, opens, read, mapped, m.first, m.first_bytes,
            m.repeat, m.repeat_bytes, m.partial, m.partial_bytes, m.first_io, m.repeat_io)
    }
}
