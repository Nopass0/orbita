//! Anonymous process-tree history for an explicitly profiled USB job.
//! Record at retirement, before auto-reap, including grandchildren. Peeks,
//! failed waits and repeated snapshots must not affect this history.
use core::fmt;

#[derive(Clone, Copy, Default)]
struct Exit {
    threads: u32,
    exec: bool,
    kept: bool,
    code: u8,
    signal: u8,
}

#[derive(Default)]
pub(in crate::runtime) struct Proof {
    children: u32,
    threads: u32,
    exits: [Exit; 32],
}

impl Proof {
    /// Individual thread termination only while a sibling can continue.
    /// Includes seccomp thread-only exits. Group teardown counts once as
    /// a process exit and does not synthesize exits for surviving threads.
    pub(in crate::runtime) fn thread(&mut self) {
        self.threads = self.threads.saturating_add(1);
    }

    pub(super) fn child(&mut self, status: i32, exec: bool, kept: bool) {
        if let Some(row) = self.exits.get_mut(self.children as usize) {
            *row = Exit {
                threads: self.threads,
                exec,
                kept,
                code: (status >> 8) as u8,
                signal: (status & 127) as u8,
            };
        }
        self.children = self.children.saturating_add(1);
    }

    pub(in crate::runtime) fn snapshot(&self) -> (u32, u32, impl ExactSizeIterator<Item = impl fmt::Display + '_> + '_) {
        let count = (self.children as usize).min(self.exits.len());
        (self.children, self.threads, self.exits[..count].iter())
    }
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exec={} kept={} code={} signal={} threads={}",
            u8::from(self.exec), u8::from(self.kept), self.code, self.signal, self.threads)
    }
}

#[cfg(test)]
mod tests;
