//! Descriptor-backed wakeups for libuv and other user-mode event loops.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Instant, Machine, Memory, Result, files::Descriptor, process::pids::Actor};
use core::cell::RefCell;
use core::sync::atomic::{AtomicUsize, Ordering};
use alloc::collections::BTreeMap;
use alloc::rc::{Rc, Weak};
use crate::time::Duration;

#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
mod display_watchers;
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
pub(in crate::runtime) mod resume;
mod delivery;
mod identity;
use identity::Key;
mod nested;
#[cfg(test)]
mod nested_tests;
pub(super) mod inotify;
mod pipe;
mod timer;
use pipe::Pipe;
#[cfg(test)]
mod poll_queue;
#[cfg(test)]
mod local_poll;
#[cfg(test)]
mod aliases;

pub(super) const IN: u32 = 1;
pub(super) const OUT: u32 = 4;
pub(super) const HUP: u32 = 16;
pub(super) const ERR: u32 = 8;
pub(super) const RDNORM: u32 = 0x40;
pub(super) const WRNORM: u32 = 0x100;
pub(super) const NVAL: u32 = 0x20;
const ONESHOT: u32 = 1 << 30;
const EDGE: u32 = 1 << 31;
const PIPE_SIZE: usize = 65536;

#[derive(Clone)]
struct Watch {
    mask: u32,
    data: u64,
    last: u32,
    generation: (u64, u64),
}
impl Watch {
    // Peek at exactly what epoll_wait could return, including a fresh
    // generation on an edge-triggered descriptor. Only delivery may
    // latch an edge or disarm a one-shot watch.
    fn probe(
        &self,
        source: &Source,
        sources: &BTreeMap<i32, Source>,
        nested: &mut nested::Scan,
    ) -> (u32, u32, (u64, u64)) {
        let (current, generation) = nested.sample(sources, source);
        let fresh = u32::from(generation.0 != self.generation.0) * (IN | RDNORM)
            | u32::from(generation.1 != self.generation.1) * (OUT | WRNORM);
        // The edge selects a watch. epoll_wait then reports its entire
        // current readiness mask, including a still-writable socket on
        // a read edge. An unrequested edge must not select the watch.
        let selected = current & self.mask;
        let ready = if selected & (!self.last | fresh) != 0 { selected } else { 0 };
        (current, ready, generation)
    }
}
// A saved wait must never follow a recycled descriptor or allocation.
static NEXT_COUNTER: AtomicUsize = AtomicUsize::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Endpoint {
    Shared(usize),
    Counter { id: usize, value: u64 },
}

#[derive(Default)]
struct Counter {
    id: usize,
    value: u64,
    writes: u64,
    reads: u64,
}
#[derive(Clone)]
enum Source {
    Timer(Rc<RefCell<timer::Timer>>),
    Changes(Rc<RefCell<inotify::Queue>>),
    Process(Rc<super::process::pidfd::Handle>, Rc<()>),
    Socket(super::sockets::Shared),
    Counter {
        count: Rc<RefCell<Counter>>,
        semaphore: bool,
    },
    Pipe {
        buf: Rc<RefCell<Pipe>>,
        output: bool,
        _end: Rc<()>,
        peer: Weak<()>,
    },
    Queue(EpollSet),
}

type EpollSet = Rc<RefCell<delivery::Queue>>;

#[derive(Default)]
struct QueueScan<'a> {
    last: Option<(&'a EpollSet, u32)>,
    nested: nested::Scan,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    counts: [u64; 2],
}

impl<'a> QueueScan<'a> {
    fn flags(&mut self, sources: &BTreeMap<i32, Source>, source: &'a Source, interest: u32) -> u32 {
        let Source::Queue(queue) = source else { return source.ready() };
        if interest & (IN | RDNORM) == 0 {
            return 0;
        }
        if let Some((prior, ready)) = self.last && Rc::ptr_eq(prior, queue) {
            return ready;
        }
        // A readable epoll descriptor exposes neither the flags nor the
        // user data of the inner descriptor. Only epoll_wait delivers it.
        let pending = queue.borrow().watches.iter().any(|(key, watch)| {
            watch.mask != 0 && sources.get(&key.live).is_some_and(|s| watch.probe(s, sources, &mut self.nested).1 != 0)
        });
        let ready = if pending { IN | RDNORM } else { 0 };
        self.last = Some((queue, ready));
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        {
            self.counts[0] += 1;
            self.counts[1] += u64::from(pending);
        }
        ready
    }
}

#[derive(Default)]
pub(super) struct Events(
    BTreeMap<i32, Source>,
    // Poll table checks and readable results, including scheduler rechecks.
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(in crate::runtime) [u64; 2],
    // Main poll at entry: slots, all/read/write, RDNORM-only and service classes.
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(in crate::runtime) Option<Interests>,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) resume::Resumed,
);

impl Clone for Events {
    fn clone(&self) -> Self {
        // Watch keys are process-local descriptors. Preserve aliases within
        // each table, but let a forked helper close and reuse its own numbers.
        let mut queues = BTreeMap::new();
        Self(
            self.0
                .iter()
                .map(|(&fd, source)| {
                    let copy = match source {
                        Source::Queue(q) => Source::Queue(
                            queues
                                .entry(Rc::as_ptr(q))
                                .or_insert_with(|| Rc::new(RefCell::new(q.borrow().clone())))
                                .clone(),
                        ),
                        other => other.clone(),
                    };
                    (fd, copy)
                })
                .collect(),
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
            [0; 2],
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
            None,
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
            resume::Resumed::default(),
        )
    }
}

/// An open description retained while a message is in flight. Descriptor
/// numbers belong to each process and must never be passed as object IDs.
#[derive(Clone)]
pub(super) struct Passed {
    descriptor: Descriptor,
    source: Option<Source>,
}

impl Passed {
    #[cfg(not(feature = "tools"))]
    pub(super) fn keymap(lease: Rc<super::locks::Lease>) -> Self {
        Self { descriptor: Descriptor::keymap(lease), source: None }
    }

    /// Only a readable open file in this overlay may back a display pool.
    /// Keep its lease, not its process-local descriptor number or pathname.
    pub(super) fn into_display_file(self) -> Result<Descriptor> {
        let d = self.descriptor;
        if self.source.is_some() || d.lock.is_none()
            || !matches!(d.status() & (0x20_0000 | 3), 0 | 2)
        {
            return Err(13);
        }
        Ok(d)
    }

    pub(super) fn socket(&self) -> Option<&super::sockets::Shared> {
        match &self.source {
            Some(Source::Socket(s)) => Some(s),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Waiting {
    pub(super) ep: i32,
    pub(super) address: u64,
    pub(super) count: usize,
    pub(super) deadline: Option<Instant>,
}
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
#[derive(Default)]
pub(in crate::runtime) struct Interests {
    pub(in crate::runtime) fields: [u32; 6],
    pub(in crate::runtime) readers: super::unix::observed::Readers,
}

// Only classify rows already validated and looked up by collect. The
// scheduler never copies, re-reads or queries a descriptor for the report.
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
fn poll_class(observed: &mut Interests, source: Option<&Source>, interest: u32) {
    let row = &mut observed.fields;
    let bit = match source {
        Some(Source::Counter { .. }) => 1,
        Some(Source::Pipe { output: false, .. }) => 2,
        Some(Source::Pipe { output: true, .. }) => 4,
        Some(Source::Socket(socket)) => {
            let socket = socket.borrow();
            match socket.pair() {
                None => 8,
                Some(pair) if socket.is_private_stream() => {
                    let service = pair.poll_service();
                    row[5] |= u32::from(service);
                    if service == 1 && interest & (IN | RDNORM) != 0 {
                        observed.readers.add(pair);
                    }
                    512
                }
                Some(_) => 1024,
            }
        }
        Some(Source::Timer(_)) => 16,
        Some(Source::Changes(_)) => 32,
        Some(Source::Process(..)) => 64,
        Some(Source::Queue(_)) => 128,
        None => 256,
    };
    row[0] = row[0].saturating_add(1);
    row[1] |= bit;
    if interest & (IN | RDNORM) != 0 {
        row[2] |= bit;
        if interest & IN == 0 {
            row[4] |= bit;
        }
    }
    if interest & (OUT | WRNORM) != 0 {
        row[3] |= bit;
    }
}

impl Source {
    fn endpoint(&self) -> Option<Endpoint> {
        let id = match self {
            Self::Counter { count, .. } => {
                let c = count.borrow();
                return Some(Endpoint::Counter { id: c.id, value: c.value });
            }
            Self::Pipe { _end, .. } => Rc::as_ptr(_end) as usize,
            Self::Changes(q) => Rc::as_ptr(q) as usize,
            Self::Timer(timer) => Rc::as_ptr(timer) as usize,
            Self::Socket(s) if s.borrow().pair().is_some() || s.borrow().is_private_stream() => {
                Rc::as_ptr(s) as usize
            }
            _ => return None,
        };
        Some(Endpoint::Shared(id))
    }

    fn ready(&self) -> u32 {
        self.readiness().0
    }

    // Read the mask and EPOLLET generation from one borrow of the shared
    // open description. No result survives a poll or an epoll traversal.
    #[inline]
    fn readiness(&self) -> (u32, (u64, u64)) {
        match self {
            Self::Counter { count, .. } => {
                let count = count.borrow();
                let mask = u32::from(count.value > 0) * IN
                    | u32::from(count.value < u64::MAX - 1) * OUT;
                (mask, (count.writes, count.reads))
            }
            Self::Pipe {
                buf, output, peer, ..
            } => {
                let gone = peer.strong_count() == 0;
                let pipe = buf.borrow();
                let mask = if *output {
                    u32::from(pipe.writable()) * (OUT | WRNORM) | u32::from(gone) * ERR
                } else {
                    u32::from(pipe.readable()) * (IN | RDNORM) | u32::from(gone) * HUP
                };
                (mask, pipe.generation())
            }
            // The owning Events handles epoll graphs and aliasing.
            Self::Queue(_) => (0, (0, 0)),
            Self::Timer(timer) => {
                let timer = timer.borrow();
                (timer.ready(), (timer.epoch, 0))
            }
            Self::Changes(q) => {
                let q = q.borrow();
                (q.ready(), (q.epoch, 0))
            }
            Self::Process(handle, _) => (handle.ready(), (0, 0)),
            Self::Socket(s) => {
                let mut socket = s.borrow_mut();
                let Some(pair) = socket.pair() else {
                    // Preserve the generation preceding a transport probe.
                    let generation = socket.stalled;
                    return (socket.ready(), generation);
                };
                let (mut mask, generation) = pair.readiness();
                if mask & IN != 0 {
                    mask |= RDNORM;
                }
                if mask & OUT != 0 {
                    mask |= WRNORM;
                }
                (mask, generation)
            }
        }
    }
}
impl Events {
    pub(super) fn duplicate(&mut self, old: i32, new: i32) {
        if let Some(source) = self.0.get(&old).cloned() {
            self.0.insert(new, source);
        }
    }

    pub(super) fn is_watch(&self, fd: i32) -> bool {
        matches!(self.0.get(&fd), Some(Source::Changes(_)))
    }

    // Inspect a queue without producing a readiness edge, rearming a
    // watch, peeking at user data or transferring ancillary descriptors.
    pub(super) fn unread(&self, fd: i32, confined: bool) -> Option<Result<usize>> {
        Some(match self.0.get(&fd)? {
            Source::Pipe { buf, .. } => Ok(buf.borrow().unread()),
            Source::Changes(_) if confined => Err(13),
            Source::Changes(queue) => Ok(queue.borrow().unread()),
            Source::Socket(socket) => socket.borrow().unread(),
            _ => Err(25),
        })
    }

    pub(super) fn is_pipe(&self, n: i32) -> bool {
        matches!(self.0.get(&n), Some(Source::Pipe { .. }))
    }
    pub(super) fn has(&self, n: i32) -> bool {
        self.0.contains_key(&n)
    }
    pub(super) fn close(&mut self, n: i32) {
        let Some(source) = self.0.remove(&n) else { return };
        // Only search for aliases when at least one queue used this fd.
        // All queues in this table can use the same surviving descriptor.
        let mut alias = None;
        for entry in self.0.values() {
            if let Source::Queue(queue) = entry {
                queue.borrow_mut().detach(n, || *alias.get_or_insert_with(|| {
                    self.0.iter().find_map(|(&fd, s)| s.same(&source).then_some(fd))
                }));
            }
        }
    }
    pub(super) fn process(&self, fd: i32) -> Option<u64> {
        if let Source::Process(handle, _) = self.0.get(&fd)? {
            Some(handle.pid)
        } else {
            None
        }
    }
    pub(super) fn socket(&self, fd: i32) -> Option<super::sockets::Shared> {
        if let Some(Source::Socket(s)) = self.0.get(&fd) {
            Some(s.clone())
        } else {
            None
        }
    }
    // Snapshot the shared endpoint, never the descriptor number alone.
    pub(super) fn local_endpoint(&self, fd: i32) -> Option<Endpoint> {
        self.0.get(&fd)?.endpoint()
    }
    pub(super) fn local_ready(&self, fd: i32, endpoint: Endpoint) -> Option<u32> {
        let source = self.0.get(&fd)?;
        match (endpoint, source.endpoint()?) {
            (Endpoint::Counter { id, value }, Endpoint::Counter { id: live, value: now })
                if id == live =>
            {
                // POLLOUT promises room for one, not necessarily the entire
                // increment. After overflow retry only on a decrease. A
                // partial semaphore read can leave the writer parked again.
                Some(u32::from(now > 0) * IN | u32::from(now < value) * OUT)
            }
            (Endpoint::Shared(a), Endpoint::Shared(b)) if a == b => Some(source.ready()),
            _ => None,
        }
    }
    pub(super) fn has_socket(&self) -> bool {
        self.0.values().any(|s| matches!(s, Source::Socket(_)))
    }
    pub(super) fn reset_edge(&mut self, fd: i32) {
        // A peek on every syscall can be as expensive as a read. Only
        // inspect the endpoint if a watch actually has a latched edge.
        let mut ready = None;
        for obj in self.0.values() {
            if let Source::Queue(map) = obj {
                for (_, watch) in map.borrow_mut().watches.range_mut(Key::bound(fd)) {
                    if watch.last != 0 {
                        watch.last &= *ready.get_or_insert_with(|| self.0.get(&fd).map_or(0, Source::ready));
                    }
                }
            }
        }
    }
    pub(super) fn read(&mut self, vm: &mut Memory, fd: i32, p: u64, n: usize) -> Result<u64> {
        let size = match self.0.get_mut(&fd).ok_or(9)? {
            Source::Socket(s) => {
                let result = s.borrow_mut().read(vm, p, n, false, None);
                self.reset_edge(fd);
                return result;
            }
            Source::Changes(q) => q.borrow_mut().read(vm, p, n)?,
            Source::Timer(timer) => timer.borrow_mut().read(vm, p, n)?,
            Source::Counter { count, semaphore } => {
                let mut count = count.borrow_mut();
                if n < 8 {
                    return Err(22);
                }
                if count.value == 0 {
                    return Err(11);
                }
                let v = if *semaphore { 1 } else { count.value };
                vm.put(p, v)?;
                count.value -= v;
                count.reads = count.reads.wrapping_add(1);
                // A consumed counter can only become readable again on a
                // write. Its shared generation re-arms every alias and
                // nested watch without scanning all epoll queues here.
                return Ok(8);
            }
            Source::Pipe {
                buf,
                output: false,
                peer,
                ..
            } => {
                let mut pipe = buf.borrow_mut();
                if !pipe.readable() && peer.strong_count() != 0 && n > 0 {
                    return Err(11);
                }
                pipe.read(n, |bytes| vm.write(p, bytes))?
            }
            _ => return Err(9),
        };
        self.reset_edge(fd);
        Ok(size as u64)
    }
    pub(super) fn write(&mut self, fd: i32, bytes: &[u8], pid: impl Into<Actor>) -> Result<u64> {
        let n = match self.0.get_mut(&fd).ok_or(9)? {
            Source::Socket(s) => {
                let result = s.borrow_mut().write(bytes, None, pid);
                self.reset_edge(fd);
                return result;
            }
            Source::Timer(_) => return Err(22),
            Source::Counter { count, .. } => {
                let mut count = count.borrow_mut();
                let n = u64::from_le_bytes(bytes.get(..8).ok_or(22)?.try_into().unwrap());
                if n == u64::MAX {
                    return Err(22);
                }
                count.value = count
                    .value
                    .checked_add(n)
                    .filter(|&v| v != u64::MAX)
                    .ok_or(11)?;
                count.writes = count.writes.wrapping_add(1);
                // Likewise only a read can restore space after saturation.
                // Poll still samples the current value for both directions.
                return Ok(8);
            }
            Source::Pipe {
                buf,
                output: true,
                peer,
                ..
            } => {
                if peer.strong_count() == 0 {
                    return Err(32);
                }
                buf.borrow_mut().write(bytes)?
            }
            _ => return Err(9),
        };
        self.reset_edge(fd);
        Ok(n as u64)
    }
    fn control(&mut self, vm: &Memory, ep: i32, op: u64, fd: i32, p: u64) -> Result<u64> {
        if ep == fd {
            return Err(22);
        }
        let source = self.0.get(&fd).ok_or(1)?;
        let Source::Queue(watches) = self.0.get(&ep).ok_or(9)? else {
            return Err(22);
        };
        let key = watches.borrow().key(&self.0, fd, source)?;
        if let Source::Queue(other) = source {
            if Rc::ptr_eq(other, watches) {
                return Err(22);
            }
            if op == 1 && !watches.borrow().watches.contains_key(&key) {
                nested::admit(&self.0, watches, other)?;
            }
        }
        let mut queue = watches.borrow_mut();
        if op == 2 {
            queue.remove(key).ok_or(2)?;
            return Ok(0);
        }
        if op != 1 && op != 3 {
            return Err(22);
        }
        if op == 1 && queue.watches.contains_key(&key) {
            return Err(17);
        }
        // Retained aliases must not multiply the previous per-queue bound.
        if op == 1 && queue.watches.len() >= super::DESCRIPTOR_LIMIT as usize {
            return Err(28);
        }
        if op == 3 && !queue.watches.contains_key(&key) {
            return Err(2);
        }
        let mut data = [0; 12];
        vm.copy_out(p, &mut data)?;
        let mask = u32::from_le_bytes(data[..4].try_into().unwrap()) | HUP | ERR;
        let data = u64::from_le_bytes(data[4..].try_into().unwrap());
        queue.forget(key);
        queue.watches.insert(
            key,
            Watch {
                data,
                mask,
                last: 0,
                generation: (0, 0),
            },
        );
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        if let Source::Socket(socket) = source
            && let Some(pair) = socket.borrow().pair()
        {
            pair.note_registration();
        }
        Ok(0)
    }

    pub(super) fn collect(
        &mut self,
        vm: &mut Memory,
        fds: &BTreeMap<i32, Descriptor>,
        wait: Waiting,
    ) -> Result<u64> {
        self.collect_at_entry(
            vm, fds, wait,
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
            None,
        )
    }

    fn collect_at_entry(
        &mut self,
        vm: &mut Memory,
        fds: &BTreeMap<i32, Descriptor>,
        wait: Waiting,
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        mut classes: Option<&mut Interests>,
    ) -> Result<u64> {
        if wait.ep == -1 {
            let mut count = 0;
            // Repeated slots and aliases of the last poll set need only
            // one scan. No cache survives this copy of the pollfd array.
            let mut queues = QueueScan::default();
            let size = wait.count.checked_mul(8).ok_or(22)?;
            let mut rows = [0; 32 * 8];
            // A single batch checks the entire table while copying it.
            // For larger tables validate even the tail before writing any
            // revents. Repeat both validation and copying on every wake.
            if size > rows.len() {
                vm.writable(wait.address, size)?;
                vm.readable(wait.address, size)?;
            }
            let mut offset = 0;
            while offset < size {
                let base = wait.address + offset as u64;
                let batch = (size - offset).min(rows.len());
                vm.copy_out_for_update(base, &mut rows[..batch])?;
                for (i, row) in rows[..batch].chunks_exact(8).enumerate() {
                    let slot = u64::from_le_bytes(row.try_into().unwrap());
                    let fd = slot as i32;
                    let interest = (slot >> 32) as u16 as u32;
                    // 0..=2 can be closed and reused like any other fd.
                    let flags = if fd < 0 {
                        0
                    } else if let Some(source) = self.0.get(&fd) {
                        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
                        if let Some(row) = classes.as_deref_mut() {
                            poll_class(row, Some(source), interest);
                        }
                        queues.flags(&self.0, source, interest)
                    } else {
                        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
                        if let Some(row) = classes.as_deref_mut() {
                            poll_class(row, None, interest);
                        }
                        fds.get(&fd).map_or(NVAL, Descriptor::poll_file)
                    } & (interest | HUP | ERR | NVAL);
                    // Never write back the input fields. Unchanged revents
                    // already have the required value.
                    if (slot >> 48) as u32 != flags {
                        vm.write(base + 8 * i as u64 + 6, &(flags as u16).to_le_bytes())?;
                    }
                    if flags != 0 {
                        count += 1;
                    }
                }
                offset += batch;
            }
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
            for (total, delta) in self.1.iter_mut().zip(queues.counts) {
                *total = total.saturating_add(delta);
            }
            return Ok(count);
        }
        let Source::Queue(watches) = self.0.get(&wait.ep).ok_or(9)? else {
            return Err(22);
        };
        watches.borrow_mut().deliver(&self.0, vm, wait)
    }
}
impl Machine<'_> {
    pub(super) fn capture(&self, fd: i32) -> Result<Passed> {
        let descriptor = self.fds.get(&fd).ok_or(9)?.clone();
        let src = self.events.0.get(&fd);
        // An epoll set indexes a process-local table. Do not copy those
        // watches into a different process where the numbers may be reused.
        // Namespace handles and controls cannot be delegated using SCM_RIGHTS.
        if descriptor.user_control().is_some()
            || descriptor.namespace().is_some()
            || matches!(src, Some(Source::Queue(_)))
        {
            return Err(95);
        }
        Ok(Passed {
            descriptor,
            source: src.cloned(),
        })
    }

    pub(super) fn install(&mut self, passed: Passed, cloexec: bool) -> Result<i32> {
        let mut descriptor = passed.descriptor;
        descriptor.cloexec = cloexec;
        let fd = self.add(descriptor, 0)? as i32;
        if let Some(source) = passed.source {
            self.events.0.insert(fd, source);
        }
        Ok(fd)
    }

    pub(super) fn socket_event(&mut self, s: super::sockets::Shared, flags: u64) -> Result<u64> {
        self.event(Source::Socket(s), flags)
    }
    pub(super) fn process_event(
        &mut self,
        handle: Rc<super::process::pidfd::Handle>,
        flags: u64,
    ) -> Result<u64> {
        self.event(Source::Process(handle, Rc::new(())), 0x80000 | 2 | flags)
    }

    fn event(&mut self, obj: Source, flags: u64) -> Result<u64> {
        let name = match &obj {
            Source::Process(..) => "pidfd",
            Source::Socket(_) => "socket",
            Source::Counter { .. } => "eventfd",
            Source::Timer(_) => "timerfd",
            Source::Changes(_) => "inotify",
            Source::Pipe { .. } => "pipe",
            Source::Queue(_) => "eventpoll",
        };
        let n = self.add(Descriptor::new(format!("anon_inode:[{name}]"), 0, flags), 0)?;
        self.events.0.insert(n as i32, obj);
        Ok(n)
    }
    fn pipe(&mut self, p: u64, flags: u64) -> Result<u64> {
        if flags & !0x80800 != 0 {
            return Err(22);
        }
        self.vm.writable(p, 8)?;
        let buf = Rc::new(RefCell::new(Pipe::default()));
        let reader = Rc::new(());
        let writer = Rc::new(());
        let other = Rc::downgrade(&reader);
        let a = self.event(
            Source::Pipe {
                _end: reader,
                peer: Rc::downgrade(&writer),
                buf: buf.clone(),
                output: false,
            },
            flags,
        )?;
        match self.event(
            Source::Pipe {
                buf,
                output: true,
                _end: writer,
                peer: other,
            },
            flags | 1,
        ) {
            Ok(b) => {
                self.vm.put(p, a | (b << 32))?;
                Ok(0)
            }
            Err(e) => {
                self.fds.remove(&(a as i32));
                self.events.close(a as i32);
                Err(e)
            }
        }
    }
    fn poll_events(
        &mut self,
        ep: i32,
        address: u64,
        count: u64,
        timeout: u64,
        timespec: bool,
        sigset: (u64, u64),
    ) -> Result<u64> {
        let temporary = match sigset {
            (0, _) => None,
            (address, 8) => Some(self.vm.word(address)?),
            _ => return Err(22),
        };
        let duration = if timespec {
            (timeout != 0).then(|| self.timespec(timeout)).transpose()?
        } else {
            (timeout as i32 >= 0).then(|| Duration::from_millis(u64::from(timeout as u32)))
        };
        let mut request = Waiting {
            ep,
            address,
            count: count as usize,
            deadline: None,
        };
        // Zero-time probes have no deadline to arm. Avoid two clock
        // reads on this frequent path through graphical event loops.
        let probe = duration.is_some_and(|d| d.is_zero());
        if let Some(duration) = duration.filter(|_| !probe) {
            request.deadline = Some(Instant::now().checked_add(duration).ok_or(22)?);
        }
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        let mut classes = (!probe && ep == -1).then(Interests::default);
        let ready = self.events.collect_at_entry(
            &mut self.vm, &self.fds, request,
            #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
            classes.as_mut(),
        )?;
        if ready == 0 {
            // A zero-time epoll query returns after checking the ready
            // list. ppoll still tests for pending signals in this case.
            if ep != -1 && probe {
                return Ok(0);
            }
            // No fallible memory access follows the mask switch.
            if self.local.poll_interrupted(temporary, &self.dispositions) {
                return Err(4);
            }
            if probe {
                self.local.finish_poll();
            } else {
                #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
                if let Some(interest) = classes {
                    if self.family.pid() == 1 && self.tid == self.family.local_pid() {
                        self.events.2 = Some(interest);
                    } else {
                        self.local.display_readers = interest.readers;
                    }
                }
                #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
                if self.family.pid() == 1 && self.tid == self.family.local_pid() {
                    self.events.3.arm(ep == -1
                        && duration.is_some_and(|d| d >= Duration::from_secs(1))
                        && self.fs.resources.as_ref().is_some_and(|r| r.archive_counts()[1] != 0));
                }
                self.wait_events(request);
            }
        }
        Ok(ready)
    }

    pub(super) fn event_syscall(&mut self, n: u64, [a, b, c, d, e, f]: [u64; 6]) -> Result<u64> {
        match n {
            22 => self.pipe(a, 0),
            293 => self.pipe(a, b),
            253..=255 | 294 => self.inotify(n, a, b, c),
            283 | 286 | 287 => self.timerfd(n, a, b, c, d),
            284 | 290 => {
                // The syscall takes an int. The filter already saw the full register.
                let flags = if n == 290 { b & 0xffff_ffff } else { 0 };
                if flags & !0x80801 != 0 {
                    return Err(22);
                }
                self.event(
                    Source::Counter {
                        count: Rc::new(RefCell::new(Counter {
                            id: NEXT_COUNTER.fetch_add(1, Ordering::Relaxed),
                            value: a & 0xffff_ffff,
                            ..Counter::default()
                        })),
                        semaphore: flags & 1 != 0,
                    },
                    // EFD_SEMAPHORE controls reads, not the file access mode.
                    (flags & !1) | 2,
                )
            }
            213 | 291 => {
                if (n == 213 && a == 0) || (n == 291 && a & !0x80000 != 0) {
                    return Err(22);
                }
                self.event(Source::Queue(Rc::default()), if n == 291 { a } else { 0 })
            }
            233 => self.events.control(&self.vm, a as i32, b, c as i32, d),
            7 | 271 => {
                if b > self.limits[7].0 {
                    return Err(22);
                }
                let mask = if n == 271 { (d, e) } else { (0, 0) };
                self.poll_events(-1, a, b, c, n == 271, mask)
            }
            232 | 281 | 441 => {
                if a as i32 == -1 {
                    return Err(9);
                }
                if c == 0 || c > i32::MAX as u64 / 12 {
                    return Err(22);
                }
                let mask = if n == 232 { (0, 0) } else { (e, f) };
                self.poll_events(a as i32, b, c, d, n == 441, mask)
            }
            _ => Err(38),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn poll_timespec_checks_both_full_words_before_collecting() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let next = p + 4096;
        let timeout = next - 15;
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let poll = [p, 1, timeout, 0, 0, 0];
        let epoll = [ep, p, 1, timeout, 0, 0];
        m.vm.put(p, u64::MAX).unwrap(); // Ignored fd, stale revents.
        for (secs, nanos) in [(1 << 63, 0), (0, 1_000_000_000), (0, 1 << 32)] {
            m.vm.put(timeout, secs).unwrap();
            m.vm.put(timeout + 8, nanos).unwrap();
            assert_eq!(m.event_syscall(271, poll), Err(22));
            assert_eq!(m.event_syscall(441, epoll), Err(22));
        }
        m.vm.write(timeout, &[0; 16]).unwrap();
        m.vm.protect(next, 4096, 0).unwrap();
        assert_eq!(m.event_syscall(271, poll), Err(14));
        assert_eq!(m.event_syscall(441, epoll), Err(14));
        assert_eq!(m.vm.word(p), Ok(u64::MAX));
        m.vm.protect(next, 4096, 1).unwrap();
        assert_eq!(m.event_syscall(271, poll), Ok(0));
        assert_eq!(m.vm.word(p), Ok(u64::MAX >> 16));
        assert_eq!(m.event_syscall(441, epoll), Ok(0));
    }

    #[test]
    fn epoll_delivers_user_data_and_rearms_edges_after_read() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        m.vm.put(p, (IN | EDGE) as u64).unwrap();
        m.vm.put(p + 4, 0x1122334455667788).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p, 0, 0]), Ok(0));
        for i in 1..4u64 {
            m.events.write(fd as i32, &i.to_le_bytes(), 1).unwrap();
            assert_eq!(m.event_syscall(232, [ep, p + 24, 4, 0, 0, 0]), Ok(1));
            assert_eq!(m.vm.word(p + 28), Ok(0x1122334455667788));
            assert_eq!(m.event_syscall(232, [ep, p + 24, 4, 0, 0, 0]), Ok(0));
            m.events.read(&mut m.vm, fd as i32, p + 48, 8).unwrap();
            assert_eq!(m.vm.word(p + 48), Ok(i));
        }
    }
    #[test]
    fn poll_rechecks_unaligned_tables_across_batches_without_rewriting_inputs() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let base = m.vm.allocate(8192, 4096, 3).unwrap();
        let p = base + 4096 - 31 * 8 - 7;
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        let word = |n: u64| n | (u64::from(IN) << 32);
        let disabled = word(u64::from(u32::MAX));
        for i in 0..65 {
            let input = match i {
                31 | 32 => word(fd),
                64 => word(999),
                _ => disabled,
            };
            m.vm.put(p + i * 8, input | (0xffff << 48)).unwrap();
        }
        m.vm.write(p - 1, &[19]).unwrap();
        m.vm.write(p + 65 * 8, &[27]).unwrap();
        let poll = [p, 65, 0, 0, 0, 0];
        assert_eq!(m.event_syscall(7, poll), Ok(1));
        for i in 0..65 {
            let expected = match i {
                31 | 32 => word(fd),
                64 => word(999) | (u64::from(NVAL) << 48),
                _ => disabled,
            };
            assert_eq!(m.vm.word(p + i * 8), Ok(expected));
        }
        m.vm.put(p + 64 * 8, disabled).unwrap();
        assert_eq!(m.event_syscall(7, poll), Ok(0));
        assert_eq!(m.events.write(fd as i32, &1u64.to_le_bytes(), 1), Ok(8));
        assert_eq!(m.event_syscall(7, poll), Ok(2));
        for i in [31, 32] {
            assert_eq!(m.vm.word(p + 8 * i), Ok(word(fd) | (u64::from(IN) << 48)));
        }
        assert!(m.close_fd(fd as i32));
        assert_eq!(m.event_syscall(7, poll), Ok(2));
        for i in [31, 32] {
            assert_eq!(m.vm.word(p + 8 * i), Ok(word(fd) | (u64::from(NVAL) << 48)));
        }
        assert_eq!(m.vm.read(p - 1, 1).unwrap(), [19]);
        assert_eq!(m.vm.read(p + 65 * 8, 1).unwrap(), [27]);
    }

    #[test]
    fn single_batch_poll_rechecks_permissions_and_inputs_on_wake() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let next = m.vm.allocate(8192, 4096, 3).unwrap() + 4096;
        let p = next - 32 * 8 + 1; // The last revents spans two pages.
        let disabled = u64::from(u32::MAX);
        for i in 0..32 {
            m.vm.put(p + i * 8, disabled).unwrap();
        }
        let mut regs = super::super::Registers::default();
        let poll = [p, 32, 60_000, 0, 0, 0];
        assert_eq!(m.event_syscall(7, poll), Ok(0));
        m.vm.protect(next, 4096, 1).unwrap();
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(regs.rax as i64, -14);
        m.vm.put(p, u64::MAX).unwrap();
        assert_eq!(m.event_syscall(7, poll), Err(14));
        assert_eq!(m.vm.word(p), Ok(u64::MAX));

        m.vm.protect(next, 4096, 3).unwrap();
        assert_eq!(m.event_syscall(7, poll), Ok(0));
        assert_eq!(m.vm.word(p), Ok(disabled | (0xffff << 32)));
        let last = p + 31 * 8;
        m.vm.put(last, 999).unwrap();
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(regs.rax, 1);
        assert_eq!(m.vm.word(last), Ok(999 | (u64::from(NVAL) << 48)));
    }

    #[test]
    fn quiet_poll_still_checks_the_last_page_before_writing_any_revents() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let base = m.vm.allocate(8192, 4096, 3).unwrap();
        let p = base + 4096 - 32 * 8;
        let disabled = u64::from(u32::MAX);
        for i in 0..33 {
            m.vm.put(p + i * 8, disabled).unwrap();
        }
        let poll = [p, 33, 0, 0, 0, 0];
        m.vm.protect(base + 4096, 4096, 1).unwrap();
        assert_eq!(m.event_syscall(7, poll), Err(14));
        m.vm.put(p, u64::MAX).unwrap();
        assert_eq!(m.event_syscall(7, poll), Err(14));
        assert_eq!(m.vm.word(p), Ok(u64::MAX));
        m.vm.protect(base + 4096, 4096, 0).unwrap();
        assert_eq!(m.event_syscall(7, poll), Err(14));
        assert_eq!(m.vm.word(p), Ok(u64::MAX));
        assert_eq!(m.event_syscall(7, [u64::MAX, 0, 0, 0, 0, 0]), Ok(0));
    }

    #[test]
    fn poll_uses_open_descriptions_including_reused_standard_numbers() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let all = (IN | OUT | RDNORM | WRNORM) as u64;
        let place = |m: &mut Machine<'_>, index: u64, fd: i32, mask: u64| {
            let word = (fd as u32 as u64) | (mask << 32) | (0xffff << 48);
            m.vm.put(p + index * 8, word).unwrap();
        };
        place(&mut m, 0, 0, all);
        place(&mut m, 1, 1, OUT as u64);
        place(&mut m, 2, -1, all);
        place(&mut m, 3, 97, 0);
        assert_eq!(m.event_syscall(7, [p, 4, 0, 0, 0, 0]), Ok(3));
        let revents = |m: &Machine<'_>, index: u64| m.vm.word(p + index * 8).unwrap() >> 48;
        assert_eq!(revents(&m, 0), HUP as u64);
        assert_eq!(revents(&m, 1), OUT as u64);
        assert_eq!(revents(&m, 2), 0);
        assert_eq!(revents(&m, 3), NVAL as u64);

        assert!(m.close_fd(0));
        assert_eq!(m.event_syscall(7, [p, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(revents(&m, 0), NVAL as u64);
        m.vm.write(p + 80, b"/dev/null\0").unwrap();
        assert_eq!(m.files(2, [p + 80, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(33, [0, 97, 0, 0, 0, 0]), Ok(97));
        place(&mut m, 3, 97, IN as u64);
        m.vm.write(p + 48, &[0; 16]).unwrap();
        assert_eq!(m.event_syscall(271, [p, 4, p + 48, 0, 0, 0]), Ok(3));
        assert_eq!(revents(&m, 0), all);
        assert_eq!(revents(&m, 3), IN as u64);
        // Poll reports completion, not authorization to write a read-only file.
        assert_eq!(m.files(1, [97, p + 80, 1, 0, 0, 0]), Err(9));
        assert!(m.close_fd(0));
        assert_eq!(m.files(2, [p + 80, 0x20_0000, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(7, [p, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(revents(&m, 0), NVAL as u64);
    }

    #[test]
    fn epoll_duplicate_shares_registration_and_edge_state_with_waiter() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let fd = m.event_syscall(290, [1, 0, 0, 0, 0, 0]).unwrap();
        m.events.duplicate(ep as i32, 77);
        m.vm.put(p, (IN | EDGE) as u64).unwrap();
        assert_eq!(m.event_syscall(233, [77, 1, ep, p, 0, 0]), Err(22));
        assert_eq!(m.event_syscall(233, [77, 1, fd, p, 0, 0]), Ok(0));
        let mut child = m.events.clone();
        child.close(fd as i32);
        assert_eq!(m.event_syscall(232, [ep, p + 24, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.event_syscall(232, [77, p + 24, 1, 0, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(233, [ep, 3, fd, p, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, [77, p + 24, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.event_syscall(233, [77, 2, fd, p, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(233, [ep, 2, fd, p, 0, 0]), Err(2));
    }

    #[test]
    fn drained_aliased_socket_and_unobserved_read_race_rearm_epollet() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.network(53, [1, 1 | 0x800, 0, p, 0, 0]).unwrap();
        let pair = m.vm.word(p).unwrap();
        let (reader, writer) = (pair as u32 as i32, (pair >> 32) as i32);
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        m.events.duplicate(reader, 77);
        m.vm.put(p, (IN | EDGE) as u64).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, reader as u64, p, 0, 0]), Ok(0));
        let args = [ep, p + 24, 4, 0, 0, 0];
        for i in 0..3 {
            m.events.write(writer, b"X", 1).unwrap();
            assert_eq!(m.event_syscall(232, args), Ok(1));
            assert_eq!(m.event_syscall(232, args), Ok(0));
            m.events.read(&mut m.vm, 77, p + 50, 1).unwrap();
            if i == 0 {
                // This poll sees the empty queue.
                assert_eq!(m.event_syscall(232, args), Ok(0));
            } else {
                // No poll between the EAGAIN and a new arrival.
                assert_eq!(m.events.read(&mut m.vm, 77, p + 50, 1), Err(11));
                assert!(!m.defer_local_io(0, [77, p + 50, 1, 0, 0, 0]));
            }
        }
    }

    #[test]
    fn eventfd2_takes_int_flags_and_keeps_semaphore_out_of_f_getfl() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for high in [0, 1u64 << 32] {
            for semaphore in [0, 1] {
                let flags = high | 0x80800 | semaphore;
                let fd = m.event_syscall(290, [high | 2, flags, 0, 0, 0, 0]).unwrap();
                assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1)); // F_GETFD
                assert_eq!(m.files(72, [fd, 3, 0, 0, 0, 0]), Ok(0x802)); // F_GETFL
                for _ in 0..=semaphore {
                    assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Ok(8));
                    assert_eq!(m.vm.word(p), Ok(2 - semaphore));
                }
                assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Err(11));
                assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
            }
            assert_eq!(m.event_syscall(290, [2, high | 2, 0, 0, 0, 0]), Err(22));
        }
    }

    #[test]
    fn edge_eventfd_writes_wake_tokio_without_an_intermediate_read() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let fd = m.event_syscall(290, [0, 0x80800, 0, 0, 0, 0]).unwrap();
        m.vm.put(p, (IN | EDGE) as u64).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p, 0, 0]), Ok(0));
        let mut peer = m.events.clone();
        peer.duplicate(fd as i32, 123);
        for _ in 0..3 {
            assert_eq!(peer.write(123, &1u64.to_le_bytes(), 2), Ok(8));
            assert_eq!(m.event_syscall(232, [ep, p + 24, 1, 0, 0, 0]), Ok(1));
            assert_eq!(m.event_syscall(232, [ep, p + 24, 1, 0, 0, 0]), Ok(0));
        }
        assert_eq!(peer.write(123, &u64::MAX.to_le_bytes(), 2), Err(22));
        assert_eq!(m.event_syscall(232, [ep, p + 24, 1, 0, 0, 0]), Ok(0));
        m.events.read(&mut m.vm, fd as i32, p + 48, 8).unwrap();
        assert_eq!(m.vm.word(p + 48), Ok(3));
    }

    #[test]
    fn blocking_pipe_reader_sleeps_until_data_or_eof_and_nonblocking_stays_immediate() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.pipe(p, 0).unwrap();
        let pair = m.vm.word(p).unwrap();
        let (reader, writer) = (pair as u32 as u64, pair >> 32);
        let args = [reader, p, 1, 0, 0, 0];
        let mut regs = super::super::Registers {
            rdi: reader,
            rsi: p,
            rdx: 1,
            ..Default::default()
        };
        assert_eq!(m.files(0, args), Err(11));
        m.files(72, [reader, 4, 0x800, 0, 0, 0]).unwrap();
        assert!(!m.defer_local_io(0, args));
        m.files(72, [reader, 4, 0, 0, 0, 0]).unwrap();
        assert!(m.defer_local_io(0, args));
        let endpoint = m.events.local_endpoint(reader as i32).unwrap();
        assert_eq!(m.events.local_ready(reader as i32, endpoint), Some(0));
        assert_eq!(m.events.local_ready(writer as i32, endpoint), None);
        assert_eq!(m.events.write(writer as i32, b"x", 1), Ok(1));
        m.rotate(&mut regs, false).unwrap();
        assert!(m.tasks.take_io_retry());
        assert_eq!(m.files(0, args), Ok(1));
        assert_eq!(m.vm.read(p, 1).unwrap(), b"x");
        assert_eq!(m.files(0, args), Err(11));
        assert!(m.defer_local_io(0, args));
        m.files(3, [writer, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut regs, false).unwrap();
        assert!(m.tasks.take_io_retry());
        assert_eq!(m.files(0, args), Ok(0));
    }

    #[test]
    fn vector_pipe_reads_return_partial_progress_without_replaying_bytes() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.pipe(p, 0).unwrap();
        let pair = m.vm.word(p).unwrap();
        let (reader, writer) = (pair as u32 as u64, pair >> 32);
        for offset in [0, 16] {
            m.vm.put(p + offset, p + 64 + offset).unwrap();
            m.vm.put(p + offset + 8, 1).unwrap();
        }
        let args = [reader, p, 2, 0, 0, 0];
        assert_eq!(m.events.write(writer as i32, b"z", 1), Ok(1));
        assert_eq!(m.files(19, args), Ok(1));
        assert_eq!(m.vm.read(p + 64, 1).unwrap(), b"z");
        assert_eq!(m.files(19, args), Err(11));
        assert!(m.defer_local_io(19, args));
    }

    #[test]
    fn pipes_preserve_bytes_and_signal_peer_close() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.pipe(p, 0).unwrap();
        let fd = m.vm.word(p).unwrap();
        let (a, b) = (fd as i32, (fd >> 32) as i32);
        assert_eq!(m.events.read(&mut m.vm, a, p, 2), Err(11));
        assert_eq!(m.events.write(b, b"ab", 1), Ok(2));
        m.events.close(b);
        assert_eq!(m.events.read(&mut m.vm, a, p, 8), Ok(2));
        assert_eq!(m.vm.read(p, 2).unwrap(), b"ab");
        assert_eq!(m.events.read(&mut m.vm, a, p, 8), Ok(0));
    }
}
