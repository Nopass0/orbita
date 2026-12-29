//! Linux x86-64 process services for the native Orbita scheduler.
//! The kernel supplies checked user access and owns the page tables.
mod heap;
pub use heap::{Change, Heap};

use alloc::{boxed::Box, vec, vec::Vec};

mod descriptors;
use descriptors::Files;

const BAD_FD: u64 = -9i64 as u64;
const FAULT: u64 = -14i64 as u64;
const AGAIN: u64 = -11i64 as u64;
const INVALID: u64 = -22i64 as u64;
const PERM: u64 = -1i64 as u64;
const NOSYS: u64 = -38i64 as u64;
const TIMEOUT: u64 = -110i64 as u64;
const INTERRUPT: u64 = -4i64 as u64;
const NO_ENTRY: u64 = -2i64 as u64;
const MAX_THREADS: usize = 64;

/// Kernel-owned access to the stopped root. No address from a thread may
/// become a kernel pointer without a check against this process's map.
pub trait Memory {
    /// An exact readable slice in the current root.
    fn read(&self, address: u64, length: usize) -> Option<&[u8]>;
    /// Validate the complete output before copying a single byte.
    fn writable(&self, address: u64, length: usize) -> bool;
    /// Copy bytes to a writable user range, atomically on validation failure.
    fn write(&mut self, address: u64, data: &[u8]) -> bool;
    /// Kernel monotonic clock in nanoseconds.
    fn now(&self) -> u64;
    /// Wall clock for file metadata. Never substitute monotonic uptime.
    fn file_clock_ns(&self) -> Option<u64> {
        None
    }
}

/// CPU state at a trap. The opaque portion includes the user registers,
/// execution flags and vector state. Only these ABI-specific fields change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame<T> {
    /// Architecture's user-mode return frame, never supplied by a process.
    pub registers: T,
    /// Saved stack pointer, also the child stack on clone.
    pub sp: u64,
    /// Per-thread user TLS.
    pub fs: u64,
    /// RAX at a timer interrupt, syscall number or return value.
    pub value: u64,
    /// Re-enter the previous syscall after a wait for a descriptor.
    pub retry: bool,
}

/// A context decision with no scheduler or hardware side effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Next<T> {
    /// Return to a thread in the same address space.
    Resume(Frame<T>),
    /// Reclaim all remaining threads and report a process result.
    Exit(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Wait {
    Ready,
    Futex(u64, u32, Option<u64>),
    Events(Option<u64>),
}

struct Thread<T> {
    tid: u32,
    frame: Option<Frame<T>>,
    wait: Wait,
    clear: u64,
    mask: u64,
    alt: [u8; 24],
    name: [u8; 16],
}
impl<T> Thread<T> {
    fn new(tid: u32) -> Self {
        let mut alt = [0; 24];
        alt[8] = 2; // SS_DISABLE
        Self {
            tid,
            frame: None,
            wait: Wait::Ready,
            clear: 0,
            mask: 0,
            alt,
            name: [0; 16],
        }
    }
}

/// A process's runnable set. Exactly one thread owns the BSP at a time.
/// Siblings share the same mappings and descriptor table. A blocked thread
/// owns only a saved frame, never a kernel stack or a borrowed user slice.
pub struct Linux<T> {
    threads: Vec<Box<Thread<T>>>,
    current: usize,
    next_tid: u32,
    files: Files,
    storage: Option<Box<descriptors::storage::Storage>>,
    actions: Vec<[u8; 32]>,
    path: Vec<u8>,
    cwd: Vec<u8>,
}

fn copyout(mem: &mut impl Memory, at: u64, data: &[u8]) -> u64 {
    if mem.write(at, data) { 0 } else { FAULT }
}
fn word(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}
fn number(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}
fn string_equals(mem: &impl Memory, at: u64, wanted: &[u8]) -> bool {
    mem.read(at, wanted.len() + 1)
        .is_some_and(|s| s.starts_with(wanted) && s[wanted.len()] == 0)
}

impl<T: Copy> Linux<T> {
    /// Return the original stdin, stdout or stderr channel for a live
    /// descriptor. A duplicate may point to any of the three streams.
    pub fn console_channel(&self, fd: u64) -> Option<u64> {
        self.files.stream(fd)
    }

    /// Create a single running leader with no inherited handles besides the
    /// standard streams. Thread IDs are private to this address space.
    pub fn new(pid: u32, path: &[u8], cwd: &[u8]) -> Self {
        Self {
            threads: vec![Box::new(Thread::new(pid))],
            current: 0,
            next_tid: pid.saturating_add(1),
            files: Files::default(),
            storage: None,
            actions: vec![[0; 32]; 64],
            path: path.to_vec(),
            cwd: cwd.to_vec(),
        }
    }

    /// Attach an isolated Orbita filesystem. The executable is a shared
    /// immutable version of the exact file admitted at process creation.
    /// No credentials or data from the caller's home are mounted.
    pub fn mount(
        &mut self,
        image: alloc::sync::Arc<Vec<u8>>,
        home: &str,
        uid: u32,
        gid: u32,
    ) -> Result<(), &'static str> {
        self.mount_files(image, Some(home), uid, gid)
    }

    /// Mount only the private executable and temporary namespace. The
    /// foreground owner must supply its live desktop view on each home call.
    pub fn mount_desktop(
        &mut self,
        image: alloc::sync::Arc<Vec<u8>>,
        uid: u32,
        gid: u32,
    ) -> Result<(), &'static str> {
        self.mount_files(image, None, uid, gid)
    }

    fn mount_files(
        &mut self,
        image: alloc::sync::Arc<Vec<u8>>,
        home: Option<&str>,
        uid: u32,
        gid: u32,
    ) -> Result<(), &'static str> {
        if self.storage.is_some() {
            return Err("process volume already mounted");
        }
        let path = core::str::from_utf8(&self.path).map_err(|_| "invalid executable path")?;
        let cwd = core::str::from_utf8(&self.cwd).map_err(|_| "invalid working directory")?;
        let fs = descriptors::storage::Storage::new(path, image, cwd, home, uid, gid)
            .map_err(|_| "cannot prepare process volume")?;
        self.storage = Some(Box::new(fs));
        Ok(())
    }

    /// Whether the private namespace is still represented only by a pinned
    /// executable. Inspect this at launch and teardown without constructing it.
    #[cfg(feature = "console-profile")]
    pub fn private_pending(&self) -> bool {
        self.storage.as_ref().is_some_and(|s| s.pending())
    }

    /// Whether this syscall must unwind to the owner of the foreground volume.
    pub fn desktop_call(&self, nr: u64, fd: u64) -> bool {
        self.storage
            .as_ref()
            .is_some_and(|s| s.owner(&self.files, nr, fd) == Some(true))
    }

    /// Complete a stopped file operation synchronously. The borrowed volume
    /// never enters the saved thread state or the descriptor table.
    pub fn desktop_syscall(
        &mut self,
        mem: &mut impl Memory,
        nr: u64,
        args: [u64; 6],
        home: &mut orbita_fs::DesktopFiles<'_>,
    ) -> Option<u64> {
        self.storage
            .as_mut()?
            .syscall(&mut self.files, &mut self.cwd, mem, nr, args, Some(home))
    }

    /// Number of live threads, including blocked threads.
    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    /// Current user-visible thread identifier.
    pub fn tid(&self) -> u32 {
        self.threads[self.current].tid
    }

    fn wake(&mut self, at: u64, count: u32, bits: u32) -> u64 {
        let mut woke = 0;
        for t in &mut self.threads {
            if woke == count {
                break;
            }
            if matches!(t.wait,Wait::Futex(addr,mask,_) if at==addr && mask&bits!=0) {
                t.wait = Wait::Ready;
                woke += 1;
            }
        }
        u64::from(woke)
    }

    fn notify(&mut self) {
        for t in &mut self.threads {
            if matches!(t.wait, Wait::Events(_)) {
                t.wait = Wait::Ready;
                if let Some(frame) = &mut t.frame {
                    frame.retry = true;
                }
            }
        }
    }

    fn next(&mut self, now: u64) -> Next<T> {
        let n = self.threads.len();
        for delta in 1..=n {
            let at = (self.current + delta) % n;
            let t = &mut self.threads[at];
            let value = match t.wait {
                Wait::Ready => None,
                Wait::Futex(_, _, Some(end)) if now >= end => Some(TIMEOUT),
                Wait::Events(Some(end)) if now >= end => Some(0),
                _ => continue,
            };
            self.current = at;
            t.wait = Wait::Ready;
            let mut frame = t.frame.take().expect("parked frame");
            if let Some(v) = value {
                frame.value = v;
            }
            return Next::Resume(frame);
        }
        // Every thread is waiting on this process. Give the caller a
        // recoverable interruption instead of spinning under a kernel lock.
        let t = &mut self.threads[self.current];
        t.wait = Wait::Ready;
        let mut frame = t.frame.take().expect("last waiter");
        frame.value = INTERRUPT;
        Next::Resume(frame)
    }

    fn rotate(&mut self, frame: Frame<T>, wait: Wait, now: u64) -> Next<T> {
        let current = &mut self.threads[self.current];
        current.frame = Some(frame);
        current.wait = wait;
        self.next(now)
    }

    /// Rotate on a timer tick without changing any register of the stopped
    /// thread. Wakes expired relative and absolute waits before selection.
    pub fn tick(&mut self, frame: Frame<T>, now: u64) -> Next<T> {
        self.rotate(frame, Wait::Ready, now)
    }

    fn exit_thread(&mut self, mem: &mut impl Memory, code: i32) -> Next<T> {
        if self.threads.len() == 1 {
            return Next::Exit(code);
        }
        let t = self.threads.remove(self.current);
        if t.clear != 0 && mem.write(t.clear, &[0; 4]) {
            self.wake(t.clear, 1, u32::MAX);
        }
        // next() begins at the successor of this index.
        self.current = (self.current + self.threads.len() - 1) % self.threads.len();
        self.next(mem.now())
    }

    fn clone_thread(
        &mut self,
        mem: &mut impl Memory,
        mut frame: Frame<T>,
        [flags, stack, ptid, ctid, tls, _]: [u64; 6],
    ) -> u64 {
        const VM: u64 = 0x100;
        const SIGHAND: u64 = 0x800;
        const THREAD: u64 = 0x10000;
        const TLS: u64 = 0x80000;
        const PARENT: u64 = 0x100000;
        const CLEAR: u64 = 0x200000;
        const CHILD: u64 = 0x1000000;
        const COMMON: u64 = VM | SIGHAND | THREAD;
        const ALLOWED: u64 =
            COMMON | TLS | PARENT | CLEAR | CHILD | 0x200 | 0x400 | 0x40000 | 0x400000;
        if flags & COMMON != COMMON || flags & !ALLOWED != 0 {
            return INVALID;
        }
        if self.threads.len() == MAX_THREADS || self.next_tid > i32::MAX as u32 {
            return AGAIN;
        }
        if stack == 0
            || !mem.writable(stack - 1, 1)
            || (flags & TLS != 0 && tls != 0 && mem.read(tls, 1).is_none())
            || (flags & PARENT != 0 && !mem.writable(ptid, 4))
            || (flags & (CLEAR | CHILD) != 0 && !mem.writable(ctid, 4))
        {
            return FAULT;
        }
        let id = self.next_tid;
        self.next_tid += 1;
        let mut child = Box::new(Thread::new(id));
        if flags & PARENT != 0 && !mem.write(ptid, &id.to_le_bytes()) {
            return FAULT;
        }
        if flags & CHILD != 0 && !mem.write(ctid, &id.to_le_bytes()) {
            return FAULT;
        }
        if flags & CLEAR != 0 {
            child.clear = ctid;
        }
        if flags & TLS != 0 {
            frame.fs = tls;
        }
        frame.sp = stack;
        frame.value = 0;
        child.frame = Some(frame);
        let parent = &self.threads[self.current];
        child.name = parent.name;
        child.mask = parent.mask;
        self.threads.push(child);
        id as u64
    }

    fn futex(
        &mut self,
        mem: &impl Memory,
        [at, op, val, timeout, _, bits]: [u64; 6],
    ) -> Result<Wait, u64> {
        if at % 4 != 0 {
            return Err(INVALID);
        }
        let op = op as u32 & !128; // all memory is private
        let bits = if matches!(op, 9 | 10) {
            bits as u32
        } else {
            u32::MAX
        };
        if bits == 0 {
            return Err(INVALID);
        }
        let actual = number(mem.read(at, 4).ok_or(FAULT)?);
        if matches!(op, 1 | 10) {
            return Err(self.wake(at, val as u32, bits));
        }
        if !matches!(op, 0 | 9) {
            return Err(NOSYS);
        }
        if actual != val as u32 {
            return Err(AGAIN);
        }
        let deadline = if timeout == 0 {
            None
        } else {
            let time = mem.read(timeout, 16).ok_or(FAULT)?;
            let seconds = word(time);
            let ns = word(&time[8..]);
            if (seconds as i64) < 0 || ns >= 1_000_000_000 {
                return Err(INVALID);
            }
            let duration = seconds.saturating_mul(1_000_000_000).saturating_add(ns);
            let now = mem.now();
            let end = if op == 9 {
                duration
            } else {
                now.saturating_add(duration)
            };
            if end <= now {
                return Err(TIMEOUT);
            }
            Some(end)
        };
        Ok(Wait::Futex(at, bits, deadline))
    }

    fn signal_action(
        &mut self,
        mem: &mut impl Memory,
        signo: u64,
        new: u64,
        old: u64,
        width: u64,
    ) -> u64 {
        if width != 8 || !(1..=64).contains(&signo) || new != 0 && matches!(signo, 9 | 19) {
            return INVALID;
        }
        let slot = &mut self.actions[signo as usize - 1];
        let value = if new != 0 {
            let Some(data) = mem.read(new, 32) else {
                return FAULT;
            };
            Some(data.try_into().unwrap())
        } else {
            None
        };
        if old != 0 && !mem.write(old, slot) {
            return FAULT;
        }
        if let Some(data) = value {
            *slot = data;
        }
        0
    }

    fn signal_mask(
        &mut self,
        mem: &mut impl Memory,
        how: u64,
        new: u64,
        old: u64,
        width: u64,
    ) -> u64 {
        if width != 8 {
            return INVALID;
        }
        let slot = &mut self.threads[self.current].mask;
        let mut mask = *slot;
        if new != 0 {
            let Some(data) = mem.read(new, 8) else {
                return FAULT;
            };
            let value = word(data);
            mask = match how {
                0 => mask | value,
                1 => mask & !value,
                2 => value,
                _ => return INVALID,
            };
        }
        if old != 0 && !mem.write(old, &slot.to_le_bytes()) {
            return FAULT;
        }
        *slot = mask & !((1 << 8) | (1 << 18));
        0
    }

    fn signal_stack(&mut self, mem: &mut impl Memory, new: u64, old: u64) -> u64 {
        let slot = &mut self.threads[self.current].alt;
        let mut alt = *slot;
        if new != 0 {
            let Some(data) = mem.read(new, 24) else {
                return FAULT;
            };
            match number(&data[8..]) {
                2 => {
                    alt = [0; 24];
                    alt[8] = 2;
                }
                0 => {
                    let len = word(&data[16..]);
                    if len < 2048 {
                        return -12i64 as u64;
                    }
                    if !mem.writable(word(data), len as usize) {
                        return FAULT;
                    }
                    alt.copy_from_slice(data);
                }
                _ => return INVALID,
            }
        }
        if old != 0 && !mem.write(old, slot) {
            return FAULT;
        }
        *slot = alt;
        0
    }

    fn thread_name(&mut self, mem: &impl Memory, at: u64) -> u64 {
        let mut name = [0; 16];
        for (i, c) in name[..15].iter_mut().enumerate() {
            let Some(byte) = at.checked_add(i as u64).and_then(|a| mem.read(a, 1)) else {
                return FAULT;
            };
            if byte[0] == 0 {
                break;
            }
            *c = byte[0];
        }
        self.threads[self.current].name = name;
        0
    }

    /// Process a Linux x86-64 syscall. Return None only when the caller
    /// should dispatch to the console or the private page services. There
    /// is no automatic forwarding to either a host OS or a native SDK call.
    pub fn syscall(
        &mut self,
        mem: &mut impl Memory,
        mut frame: Frame<T>,
        nr: u64,
        args: [u64; 6],
    ) -> Option<Next<T>> {
        let [a, b, c, d, _, _] = args;
        frame.retry = false;
        if let Some(storage) = &mut self.storage
            && let Some(n) = storage.syscall(&mut self.files, &mut self.cwd, mem, nr, args, None)
        {
            frame.value = n;
            return Some(Next::Resume(frame));
        }
        frame.value = match nr {
            13 => self.signal_action(mem, a, b, c, d),
            14 => self.signal_mask(mem, a, b, c, d),
            24 => {
                frame.value = 0;
                return Some(self.rotate(frame, Wait::Ready, mem.now()));
            }
            56 => self.clone_thread(mem, frame, args),
            60 => return Some(self.exit_thread(mem, (a & 255) as i32)),
            79 => {
                let len = self.cwd.len() + 1;
                if b < len as u64 {
                    -34i64 as u64
                } else {
                    let mut path = self.cwd.clone();
                    path.push(0);
                    if mem.write(a, &path) {
                        len as u64
                    } else {
                        FAULT
                    }
                }
            }
            89 => {
                if c == 0 {
                    INVALID
                } else if string_equals(mem, a, b"/proc/self/exe") {
                    let n = (c as usize).min(self.path.len());
                    if mem.write(b, &self.path[..n]) {
                        n as u64
                    } else {
                        FAULT
                    }
                } else if string_equals(mem, a, &self.cwd) || string_equals(mem, a, &self.path) {
                    INVALID
                } else {
                    NO_ENTRY
                }
            }
            110 => 0,
            131 => self.signal_stack(mem, a, b),
            157 if a == 15 => self.thread_name(mem, b),
            157 if a == 16 => copyout(mem, b, &self.threads[self.current].name),
            157 => INVALID,
            158 if a == 0x1002 => {
                if b != 0 && mem.read(b, 1).is_none() {
                    PERM
                } else {
                    frame.fs = b;
                    0
                }
            }
            158 if a == 0x1003 => copyout(mem, b, &frame.fs.to_le_bytes()),
            158 => INVALID,
            186 => self.tid() as u64,
            202 => match self.futex(mem, args) {
                Ok(wait) => {
                    frame.value = 0;
                    return Some(self.rotate(frame, wait, mem.now()));
                }
                Err(n) => n,
            },
            204 => {
                // Foreground threads of this process run on the BSP.
                if b < 8 {
                    INVALID
                } else if mem.write(c, &1u64.to_le_bytes()) {
                    8
                } else {
                    FAULT
                }
            }
            218 => {
                self.threads[self.current].clear = a;
                self.tid() as u64
            }
            231 => return Some(Next::Exit((a & 255) as i32)),
            2 | 4 | 6 | 21 | 257 | 262 | 267 | 269 | 332 => NO_ENTRY,
            // A libc probe for robust futexes or restartable sequences
            // must use its fallback. Neither facility is registered.
            273 | 334 => NOSYS,
            _ => match self.files.call(mem, nr, args)? {
                descriptors::Result::Return(n) => n,
                descriptors::Result::Changed(n) => {
                    self.notify();
                    n
                }
                descriptors::Result::Wait(end) => {
                    frame.value = nr;
                    return Some(self.rotate(frame, Wait::Events(end), mem.now()));
                }
            },
        };
        Some(Next::Resume(frame))
    }
}

#[cfg(test)]
mod tests;
