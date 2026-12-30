//! Linux x86-64 libc state of an isolated V8 document. The static engine
//! still uses this ABI. Its only data channel is Orbita's document messages.
use super::*;

/// A document cannot clone, inherit streams or mount a filesystem. Its
/// only thread is the one stopped at the trap. The kernel retains its
/// complete frame when parking, so no second saved frame is necessary.
pub struct Document {
    tid: u32,
    clear: u64,
    mask: u64,
    actions: Vec<[u8; 32]>,
    path: &'static [u8],
}

impl Document {
    /// No allocation, child scheduler, descriptor table or copied paths.
    pub const fn new(pid: u32, path: &'static [u8]) -> Self {
        Self {
            tid: pid,
            clear: 0,
            mask: 0,
            actions: Vec::new(),
            path,
        }
    }

    /// Dispatch after the kernel has checked the document channel. Only
    /// explicitly listed page and system services may reach the caller.
    /// Neither those services nor process exit need a TLS register read.
    pub fn syscall<T>(
        &mut self,
        mem: &mut impl Memory,
        snapshot: impl FnOnce() -> Frame<T>,
        nr: u64,
        args: [u64; 6],
    ) -> Option<Next<T>> {
        let [a, b, c, d, _, _] = args;
        if matches!(
            nr,
            9..=12 | 28 | 39 | 63 | 96 | 102 | 104 | 107 | 108 | 201 | 228 | 229 | 302 | 318
        ) {
            return None;
        }
        if matches!(nr, 60 | 231) {
            return Some(Next::Exit((a & 255) as i32));
        }
        let mut frame = snapshot();
        frame.retry = false;
        frame.value = match nr {
            13 => local::signal_action(&mut self.actions, mem, a, b, c, d),
            14 => local::signal_mask(&mut self.mask, mem, a, b, c, d),
            24 => 0, // sched_yield immediately selects the only thread
            79 => local::getcwd(b"/", mem, a, b),
            89 => local::readlink(self.path, b"/", mem, a, b, c),
            158 => local::arch(&mut frame.fs, mem, a, b),
            186 => self.tid as u64,
            // No sibling can wait on a private futex. As in Linux::next,
            // a lone waiter either reached its deadline or gets EINTR.
            202 => match local::futex(|_, _, _| 0, mem, args) {
                Ok(Wait::Futex(_, _, Some(end))) if mem.now() >= end => TIMEOUT,
                Ok(_) => INTERRUPT,
                Err(n) => n,
            },
            204 => local::affinity(mem, b, c),
            218 => {
                // Last-thread exit reclaims this root without a joiner.
                self.clear = a;
                self.tid as u64
            }
            _ => NOSYS,
        };
        Some(Next::Resume(frame))
    }
}

#[cfg(test)]
mod tests;
