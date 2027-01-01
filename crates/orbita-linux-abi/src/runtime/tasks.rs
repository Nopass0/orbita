//! Guest thread scheduling. A thread owns its FS base, stack, integer and
//! vector registers. Timer stops also rotate runnable threads in CPU loops.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Instant, Machine, Registers, Result, SystemTime, UNIX_EPOCH};
use alloc::collections::VecDeque;
use crate::time::Duration;
#[cfg(all(feature = "repeat-profile", not(feature = "tools")))]
use super::launch::{Miss, Repeat};

#[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Offer {
    pub worker: u64,
    pub number: u64,
    pub tail: [u8; 2],
    #[cfg(feature = "worker-series")]
    continuations: u8,
}

#[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
impl Offer {
    // Initially entries 63 and 64 were answered locally. The following
    // pair was dispatched in full for the same TID. A continuation only
    // shifts this comparison by one successful ordinary dispatch.
    pub(super) fn alternating(self, number: u64) -> bool {
        self.number != number && self.tail.map(u64::from) == [self.number, number]
    }

    fn same(self, number: u64) -> bool {
        // Only the initial offer accepts a single-number repetition.
        #[cfg(feature = "worker-series")]
        if self.continuations != 0 {
            return false;
        }
        self.number == number
    }

    #[cfg(feature = "worker-series")]
    fn continuation(mut self, number: u64) -> Option<Self> {
        // After A B A B, only A is eligible. A second B must terminate
        // the series. Never create credit from a non-alternating pair.
        if !super::wayland::SPLIT_BUDGET || !self.alternating(number)
            || self.continuations >= super::wayland::EXTRA_RETURNS
        {
            return None;
        }
        self.number = number;
        self.tail.reverse();
        self.continuations += 1;
        Some(self)
    }
}

// Keep the paired controls and the parallel scheduler independent.
#[cfg(all(feature = "batch-turn", not(feature = "tools")))]
pub(super) const BATCH_TURN: bool = !cfg!(any(
    feature = "parallel-quantum", feature = "baseline-rotation",
    feature = "baseline-batch", feature = "extended-batch"
));

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
mod census;
mod clone3;
#[cfg(all(feature = "launch-profile", not(feature = "tools")))]
pub(super) mod launch;
#[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
mod pair;
#[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
pub(super) use pair::Parallel;
mod pi;
mod robust;
mod rseq;
#[cfg(test)]
mod eventfd;
#[cfg(test)]
mod timer;
pub(super) use rseq::Registration;

#[derive(Debug, Clone, Copy)]
enum Block {
    Child(super::process::Wait),
    Signal {
        mask: u64,
        info: u64,
        deadline: Option<Instant>,
    },
    FileLock {
        fd: i32,
        id: usize,
        request: super::locks::Request,
    },
    Events(super::events::Waiting),
    Audio {
        fd: i32,
        id: usize,
        retry: Instant,
    },
    LocalIo {
        fd: i32,
        endpoint: super::events::Endpoint,
        mask: u32,
    },
    Sleep(Instant),
    Futex {
        key: u64,
        mask: u32,
        timeout: Option<Instant>,
    },
    Pi {
        key: u64,
        timeout: Option<Instant>,
    },
}

#[derive(Default)]
pub(super) struct Tasks {
    wait: Option<Block>,
    retry_io: bool,
    pending: VecDeque<Paused>,
    // The next runnable TID from this same poll. Valid only up to the
    // first entry attempt, dispatch or return to the desktop.
    #[cfg(all(any(feature = "parallel-quantum", feature = "batch-turn"), not(feature = "tools")))]
    next_polled: Option<u64>,
    // Only the worker that just handed execution to the leader can
    // qualify. Consume this on the next selection, even if it fails.
    #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
    after_batch: Option<u64>,
    // One full worker batch for an ordinary return from the leader. Never
    // across a process switch, wait, desktop boundary or different peer.
    #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
    repeat: Option<Offer>,
    reschedule: bool,
    extended: bool,
    exiting: Option<i32>,
    terminating_signal: Option<i32>,
}
struct Paused {
    regs: Registers,
    local: super::signals::Local,
    tid: u64,
    clear_tid: u64,
    // Preserve this until the first handoff, even if a futex wake, PI
    // transfer, or an earlier poll already cleared the wait condition.
    was_blocked: bool,
    wait: Option<Block>,
}

impl Paused {
    // This check cannot consume events or change a wait or its result.
    fn blocked_at_tick(&self, now: Instant, events: &super::events::Events) -> bool {
        match self.wait {
            Some(Block::Sleep(deadline)) => deadline > now,
            Some(Block::Futex { timeout, .. } | Block::Pi { timeout, .. }) => {
                timeout.is_none_or(|deadline| deadline > now)
            }
            Some(Block::LocalIo { fd, endpoint, mask }) => {
                let local = matches!(endpoint, super::events::Endpoint::Counter { .. })
                    || events.is_pipe(fd)
                    || events
                        .socket(fd)
                        .is_some_and(|s| s.borrow().pair().is_some());
                local
                    && events
                        .local_ready(fd, endpoint)
                        .is_some_and(|r| r & mask == 0)
            }
            _ => false,
        }
    }
}

impl Tasks {
    pub(super) fn trace_waiters(&self) {
        for t in &self.pending {
            let name = String::from_utf8_lossy(&t.local.name);
            println!(
                "elf: waiting tid={} {:?} ip={:x} {:?}",
                t.tid,
                name.trim_end_matches('\0'),
                t.regs.rip,
                t.wait
            );
        }
    }

    #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
    pub(super) fn cancel_batch_turn(&mut self) {
        self.after_batch = None;
    }

    #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
    pub(super) fn cancel_repeat(&mut self) {
        self.repeat = None;
    }

    pub(super) fn take_io_retry(&mut self) -> bool {
        let retry = core::mem::take(&mut self.retry_io);
        // An I/O retry bypasses user entry and can change the readiness
        // of any other waiter from the same selection.
        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
        if retry {
            self.next_polled = None;
        }
        retry
    }

    pub(super) fn forked(
        regs: Registers,
        local: super::signals::Local,
        tid: u64,
        clear_tid: u64,
    ) -> Self {
        let mut tasks = Self::default();
        tasks.pending.push_back(Paused {
            regs,
            local,
            tid,
            clear_tid,
            was_blocked: false,
            wait: None,
        });
        tasks
    }
    pub(super) fn child_exit(&mut self, pid: u64, status: i32) {
        const CHLD: u64 = 1 << 16;
        // A sigwait consumes its own notification. Otherwise choose an
        // eligible thread, including a temporary ppoll mask, before
        // queueing for a thread that permanently blocks SIGCHLD.
        let index = self.pending.iter()
            .position(|t| matches!(t.wait, Some(Block::Signal { mask, .. }) if mask & CHLD != 0))
            .or_else(|| self.pending.iter().position(|t| t.local.unmasked(CHLD)))
            .unwrap_or(0);
        if let Some(t) = self.pending.get_mut(index) {
            t.local.child_exit(pid, status);
        }
    }
    pub(super) fn inactive_local(&self, tid: u64) -> Option<&super::signals::Local> {
        self.pending.iter().find(|t| t.tid == tid).map(|t| &t.local)
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn allows_local_replies(&self, tid: u64) -> bool {
        self.inactive_local(tid).is_some_and(|local| !local.filters.active())
    }

    // The running thread is held by Machine. All other threads in this
    // group, including blocked ones, are stopped in this queue. Check
    // every lineage before changing any thread, then copy only Arc handles.
    #[cfg(not(feature = "tools"))]
    pub(super) fn synchronize_filters(
        &mut self,
        current: &super::seccomp::Filters,
        next: &super::seccomp::Filters,
    ) -> Option<u64> {
        if let Some(task) = self.pending.iter().find(|t| !current.extends(&t.local.filters)) {
            return Some(task.tid);
        }
        for task in &mut self.pending {
            task.local.no_new_privs = true;
            task.local.filters = next.clone();
        }
        None
    }

    pub(super) fn has_siblings(&self) -> bool {
        !self.pending.is_empty()
    }
    // Blocked threads stay in pending until resumed or removed. The
    // running thread belongs to Machine, not this queue.
    pub(super) fn siblings(&self) -> impl ExactSizeIterator<Item = u64> + '_ {
        self.pending.iter().map(|task| task.tid)
    }
    pub(super) fn exists(&self, tid: u64) -> bool {
        self.pending.iter().any(|t| t.tid == tid)
    }

    // A parked process can be ruled out only when poll() would leave
    // every wait untouched. Wakeups and interrupting signals clear wait
    // synchronously. Only eventfds, pipes and connected AF_UNIX pairs can
    // be checked here. Other sockets may service I/O, and a pollfd table belongs to
    // the inactive user root.
    pub(super) fn blocked_at_tick(&self, now: Instant, events: &super::events::Events) -> bool {
        !self.pending.is_empty()
            && self.pending.iter().all(|t| t.blocked_at_tick(now, events))
    }

    pub(super) fn signal_from_parent(&mut self, bit: u64, sender: u64, uid: u32) -> Result<()> {
        // Prefer a thread specifically waiting for this signal. Otherwise
        // use an unmasked thread, or keep the signal pending while masked.
        let index = self.pending.iter()
            .position(|t| matches!(t.wait, Some(Block::Signal { mask, .. }) if mask & bit != 0))
            .or_else(|| self.pending.iter().position(|t| t.local.unmasked(bit)))
            .unwrap_or(0);
        let target = self.pending.get_mut(index).ok_or(3)?;
        target.local.parent_info(bit, sender, uid)?;
        let tid = target.tid;
        self.notify(tid, bit);
        Ok(())
    }

    pub(super) fn notify_info(
        &mut self, tid: u64, sig: u64, bit: u64, info: &[u8; 128],
    ) -> Result<()> {
        let task = self.pending.iter_mut().find(|task| task.tid == tid).ok_or(3)?;
        task.local.stage(sig, info)?;
        self.notify(tid, bit);
        Ok(())
    }

    pub(super) fn notify(&mut self, tid: u64, bit: u64) {
        if let Some(t) = self.pending.iter_mut().find(|t| t.tid == tid)
            && t.local.queue(bit)
            // An event wait must recheck descriptors before taking EINTR.
            && !matches!(t.wait, Some(Block::Events(_)))
            && !matches!(t.wait, Some(Block::Signal { mask, .. }) if mask & bit != 0)
            && t.wait.take().is_some()
        {
            t.regs.rax = (-4i64) as u64;
        }
    }
    fn wake(&mut self, key: u64, max: u64, mask: u32) -> u64 {
        let mut count = 0;
        for t in &mut self.pending {
            if count == max {
                break;
            }
            if matches!(t.wait,Some(Block::Futex{key:k,mask:m,..}) if k==key && m & mask!=0) {
                t.wait = None;
                t.regs.rax = 0;
                count += 1;
            }
        }
        count
    }
    fn poll(
        &mut self,
        now: Instant,
        events: &mut super::events::Events,
        vm: &mut super::Memory,
        family: &mut super::process::Family,
        fds: &alloc::collections::BTreeMap<i32, super::Descriptor>,
        actions: &[super::signals::Action; 64],
    ) -> Option<usize> {
        let mut first = None;
        #[cfg(all(any(feature = "parallel-quantum", feature = "batch-turn"), not(feature = "tools")))]
        {
            self.next_polled = None;
        }
        for (i, t) in self.pending.iter_mut().enumerate() {
            let mut retry_ready = false;
            match t.wait {
                Some(Block::Signal {
                    mask,
                    info,
                    deadline,
                }) => {
                    let answer = match t.local.consume(mask, info, family, vm) {
                        Ok(Some(sig)) => Ok(sig),
                        Ok(None) if deadline.is_some_and(|limit| now >= limit) => Err(11),
                        Ok(None) => continue,
                        Err(e) => Err(e),
                    };
                    t.regs.rax = answer.unwrap_or_else(|errno| (-i64::from(errno)) as u64);
                    t.wait = None;
                }
                Some(Block::FileLock { fd, id, request }) => {
                    let result = fds
                        .get(&fd)
                        .and_then(|d| d.lock.as_ref())
                        .filter(|lock| alloc::rc::Rc::as_ptr(lock) as usize == id)
                        .ok_or(9)
                        .and_then(|lock| lock.retry(request));
                    if result != Err(11) {
                        t.wait = None;
                        t.regs.rax = result.unwrap_or_else(|e| (-i64::from(e)) as u64);
                    }
                }
                Some(Block::Audio { fd, id, retry }) => {
                    if fds.get(&fd).and_then(|d| d.audio_id()) != Some(id) {
                        t.wait = None;
                        t.regs.rax = (-9i64) as u64;
                    } else {
                        retry_ready = now >= retry;
                    }
                }
                Some(Block::LocalIo { fd, endpoint, mask }) => {
                    if let Some(ready) = events.local_ready(fd, endpoint) {
                        // Keep the original syscall number and arguments
                        // intact. Only the selected task may consume data.
                        retry_ready = ready & mask != 0;
                    } else {
                        t.regs.rax = (-9i64) as u64;
                        t.wait = None;
                    }
                }
                Some(Block::Child(w)) => match family.collect(vm, w) {
                    Ok(Some(result)) => {
                        t.regs.rax = result;
                        t.wait = None;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        t.regs.rax = (-i64::from(e)) as u64;
                        t.wait = None;
                    }
                },
                Some(Block::Events(w)) => {
                    let result = events.collect(vm, fds, w);
                    // A child can write a packet, then exit before the
                    // parent runs. Ready descriptors win over a signal,
                    // just as when both are pending on initial entry.
                    let interrupted = result == Ok(0) && t.local.poll_interrupted(None, actions);
                    if interrupted {
                        t.wait = None;
                        t.regs.rax = (-4i64) as u64;
                    } else if result != Ok(0) || w.deadline.is_some_and(|d| d <= now) {
                        t.local.finish_poll();
                        t.wait = None;
                        t.regs.rax = result.unwrap_or_else(|e| (-i64::from(e)) as u64);
                    }
                    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
                    if t.wait.is_none() && family.pid() == 1 && t.tid == family.local_pid() {
                        events.3.complete(if interrupted { Err(4) } else { result });
                    }
                }
                Some(Block::Sleep(d)) if d <= now => {
                    t.wait = None;
                    t.regs.rax = 0;
                }
                Some(
                    Block::Futex {
                        timeout: Some(d), ..
                    }
                    | Block::Pi {
                        timeout: Some(d), ..
                    },
                ) if d <= now => {
                    t.wait = None;
                    t.regs.rax = (-110i64) as u64;
                }
                _ => {}
            }
            if t.wait.is_none() || retry_ready {
                if first.is_none() {
                    first = Some(i);
                    continue;
                }
                // A ready retry also occupies the next position. It must
                // never be bypassed in favour of a later ordinary frame.
                #[cfg(all(any(feature = "parallel-quantum", feature = "batch-turn"), not(feature = "tools")))]
                self.next_polled.get_or_insert(t.tid);
            }
        }
        first
    }
}

impl Machine<'_> {
    /// Private I/O suspends the guest thread without blocking the Orbita
    /// process. F_SETFL and the per-message MSG_DONTWAIT take precedence.
    pub(super) fn defer_local_io(&mut self, n: u64, args: [u64; 6]) -> bool {
        let fd = args[0] as i32;
        let flags = match n {
            #[cfg(not(feature = "tools"))]
            42 if self.events.socket(fd).is_some_and(|s| s.borrow().connecting()) => 0,
            0 | 1 | 19 | 20 | 43 | 288 => 0,
            44 | 45 | 307 => args[3],
            46 | 47 => args[2],
            _ => return false,
        };
        let reading = matches!(n, 0 | 19 | 43 | 45 | 47 | 288);
        if flags & 0x2000 == 0
            && let Some(socket) = self.events.socket(fd)
        {
            let mut socket = socket.borrow_mut();
            let epoch = if reading {
                &mut socket.stalled.0
            } else {
                &mut socket.stalled.1
            };
            *epoch = epoch.wrapping_add(1);
        }
        if flags & 0x40 != 0 || !self.fds.get(&fd).is_some_and(|d| d.status() & 0x800 == 0) {
            return false;
        }
        if let Some(id) = self.fds.get(&fd).and_then(|d| d.audio_id()) {
            if !matches!(n, 1 | 20) {
                return false;
            }
            self.tasks.wait = Some(Block::Audio {
                fd,
                id,
                retry: Instant::now() + Duration::from_millis(4),
            });
            return true;
        }
        let Some(endpoint) = self.events.local_endpoint(fd) else {
            return false;
        };
        let mask = if reading {
            super::events::IN
        } else {
            super::events::OUT
        };
        self.tasks.wait = Some(Block::LocalIo {
            fd,
            endpoint,
            mask: mask | super::events::ERR | super::events::HUP,
        });
        true
    }

    fn u32_at(&self, key: u64) -> Result<u32> {
        let mut word = [0; 4];
        self.vm.copy_out(key, &mut word)?;
        Ok(u32::from_le_bytes(word))
    }
    pub(super) fn thread(
        &mut self,
        r: &Registers,
        [flags, stack, parent, child, tls, _]: [u64; 6],
    ) -> Result<u64> {
        const VM: u64 = 0x100;
        const THREAD: u64 = 0x10000;
        const SETTLS: u64 = 0x80000;
        const PARENT_TID: u64 = 0x100000;
        const CHILD_CLEAR: u64 = 0x200000;
        const CHILD_SET: u64 = 0x1000000;
        if flags & (THREAD | VM) != (THREAD | VM) {
            return Err(38);
        }
        if self.tasks.pending.len() + 1 >= self.limits[6].0 as usize {
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            self.family.probe_pressure(super::tail::Pressure::ThreadLimit);
            return Err(11);
        }
        self.vm.writable(stack.checked_sub(8).ok_or(14)?, 8)?;
        if flags & SETTLS != 0 {
            self.vm.readable(tls, 8)?;
        }
        if flags & PARENT_TID != 0 {
            self.vm.writable(parent, 4)?
        }
        if flags & (CHILD_SET | CHILD_CLEAR) != 0 && child != 0 {
            self.vm.writable(child, 4)?
        }
        #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
        {
            if flags & PARENT_TID != 0 {
                self.vm.prepare_tid(parent)?;
            }
            if flags & CHILD_SET != 0 || (flags & CHILD_CLEAR != 0 && child != 0) {
                self.vm.prepare_tid(child)?;
            }
        }
        let raw = self.family.id()?;
        let id = self.family.scope().local(raw.into()) as u32;
        if flags & CHILD_SET != 0 {
            self.vm.write(child, &id.to_le_bytes())?
        }
        if flags & PARENT_TID != 0 {
            self.vm.write(parent, &id.to_le_bytes())?
        }
        let mut regs = *r;
        regs.rax = 0;
        regs.rsp = stack;
        if flags & SETTLS != 0 {
            regs.fs_base = tls
        }
        self.tasks.pending.push_back(Paused {
            regs,
            tid: id as u64,
            local: self.local.child(),
            clear_tid: if flags & CHILD_CLEAR != 0 { child } else { 0 },
            was_blocked: false,
            wait: None,
        });
        Ok(id as u64)
    }

    pub(super) fn timespec(&self, at: u64) -> Result<Duration> {
        let mut bytes = [0; 16];
        self.vm.copy_out(at, &mut bytes)?;
        let secs = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let nanos = u64::from_le_bytes(bytes[8..].try_into().unwrap());
        if secs > i64::MAX as u64 || nanos >= 1_000_000_000 {
            return Err(22);
        }
        Ok(Duration::new(secs, nanos as u32))
    }

    pub(super) fn deadline(&self, at: u64, absolute: bool, realtime: bool) -> Result<Instant> {
        let d = self.timespec(at)?;
        let now = Instant::now();
        let d = if !absolute {
            d
        } else if realtime {
            d.saturating_sub(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| 5)?,
            )
        } else {
            d.saturating_sub(self.start.elapsed())
        };
        now.checked_add(d).ok_or(22)
    }
    pub(super) fn nanosleep(&mut self, at: u64, absolute: bool, real: bool) -> Result<u64> {
        self.tasks.wait = Some(Block::Sleep(self.deadline(at, absolute, real)?));
        Ok(0)
    }
    pub(super) fn futex(&mut self, [key, op, n, timeout, other, arg]: [u64; 6]) -> Result<u64> {
        if key & 3 != 0 {
            return Err(22);
        }
        let method = op & !(128 | 256);
        let mask = if matches!(method, 9 | 10) {
            arg as u32
        } else {
            u32::MAX
        };
        if mask == 0 {
            return Err(22);
        }
        if matches!(method, 6 | 7 | 8 | 13) {
            return self.pi_futex(key, method, timeout, op & 256 != 0);
        }
        if self.tasks.pending.iter().any(|t| {
            matches!(t.wait, Some(Block::Pi { key: k, .. })
                if key == k || (matches!(method, 3 | 4) && other == k))
        }) {
            return Err(22);
        }
        match method {
            0 | 9 => {
                if self.u32_at(key)? != n as u32 {
                    return Err(11);
                }
                let deadline = if timeout != 0 {
                    Some(self.deadline(timeout, method == 9, op & 256 != 0)?)
                } else {
                    None
                };
                self.tasks.wait = Some(Block::Futex {
                    key,
                    mask,
                    timeout: deadline,
                });
                Ok(0)
            }
            1 | 10 => Ok(self.tasks.wake(key, n, mask)),
            3 | 4 => {
                if method == 4 && self.u32_at(key)? != arg as u32 {
                    return Err(11);
                }
                let count = self.tasks.wake(key, n, mask);
                let mut moved = 0;
                for t in &mut self.tasks.pending {
                    if moved == timeout {
                        break;
                    }
                    if let Some(Block::Futex { key: k, .. }) = &mut t.wait
                        && *k == key
                    {
                        *k = other;
                        moved += 1
                    }
                }
                Ok(count + moved)
            }
            _ => Err(38),
        }
    }
    pub(super) fn exit_thread(&mut self, code: i32) {
        self.release_pi();
        self.release_robust();
        if self.clear_tid != 0 {
            let _ = self.vm.write(self.clear_tid, &[0; 4]);
            self.tasks.wake(self.clear_tid, 1, u32::MAX);
        }
        if self.tasks.pending.is_empty() {
            self.exit = Some(code)
        } else {
            #[cfg(all(feature = "source-child-proof", not(feature = "tools")))]
            self.family.child_proof.thread();
            self.tasks.exiting = Some(code)
        }
    }

    pub(super) fn terminate_signal(&mut self, signal: u64) {
        self.tasks.terminating_signal = Some(signal as i32);
        self.exit = Some(128 + signal as i32);
    }

    // Take the offer before ring 3. Only a normal, unfiltered worker entry
    // can use it. A timer, fault or deferred operation consumes this chance
    // without affecting any future entry. A queued signal always wins.
    #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
    pub(super) fn take_repeat(&mut self, local: bool) -> Option<Offer> {
        if self.tid == 1 {
            return None;
        }
        let key = self.tasks.repeat.take()?;
        if !local || key.worker != self.tid || self.family.pid() != 1
            || self.tasks.reschedule || self.family.rotate
            || self.exit.is_some() || self.tasks.exiting.is_some()
            || self.tasks.wait.is_some() || self.local.ready_signals() != 0
            || self.should_pause() || self.expires.is_some_and(|limit| Instant::now() >= limit)
            || !self.display.as_deref().is_some_and(|d| d.allow_batch_handoff(
                #[cfg(feature = "worker-budget")] true,
            ))
            || !self.tasks.pending.iter().any(|t| t.tid == 1 && t.wait.is_none()
                && !t.was_blocked && t.local.ready_signals() == 0)
        {
            return None;
        }
        #[cfg(feature = "repeat-profile")]
        self.launch.repeat(Repeat::Eligible);
        if !super::wayland::REPEAT_HANDOFF {
            return None;
        }
        #[cfg(feature = "repeat-profile")]
        self.launch.repeat(Repeat::Issued);
        Some(key)
    }

    #[cfg(all(test, not(feature = "tools")))]
    pub(super) fn after_syscall(
        &mut self,
        r: &mut Registers,
        completed: u16,
        number: u64,
        success: bool,
    ) -> core::result::Result<(), String> {
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome"))]
        let completed = crate::kernel::LocalReplies::count_only(completed);
        self.after_entry(r, completed, number, success, #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))] None)
    }

    // A run of consecutive local queries can outlive many other useful
    // quanta before the next timer. At a real full-batch stop, give the
    // regular thread queue one chance to run if the window builder is ready.
    // Do not emulate a tick, select a TID out of order or switch roots.
    #[cfg(not(feature = "tools"))]
    pub(super) fn after_entry(
        &mut self,
        r: &mut Registers,
        batch: crate::kernel::LocalReplies,
        number: u64,
        success: bool,
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))] repeat: Option<Offer>,
    ) -> core::result::Result<(), String> {
        use crate::kernel::LocalCalls;

        let completed = LocalCalls::count(batch);
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
        let paired = repeat.is_some_and(|key| key.alternating(number));
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
        let early = super::wayland::REPEAT_HANDOFF && completed == 0 && success
            && repeat.is_some_and(|key| key.worker == self.tid && self.family.pid() == 1
                && (key.same(number) || paired))
            && LocalCalls::accepts(number);
        #[cfg(feature = "repeat-profile")]
        if early {
            self.launch.repeat(Repeat::Matched);
            if paired {
                self.launch.paired_match();
            }
        } else if let Some(key) = repeat {
            if completed != 0 || key.worker != self.tid || self.family.pid() != 1 {
                self.launch.missed(Miss::Invalid);
            } else if !success {
                self.launch.missed(Miss::Failed);
            } else if self.tasks.wait.is_some() {
                self.launch.missed(Miss::Blocked);
            } else if !LocalCalls::accepts(number) {
                self.launch.missed(Miss::Other);
            } else {
                self.launch.other_local(key, number);
            }
        }
        #[cfg(not(any(feature = "repeat-profile", feature = "worker-budget")))]
        let early = false;
        if !cfg!(any(feature = "baseline-batch", feature = "baseline-rotation"))
            && (LocalCalls::full(completed) || early)
            && success && LocalCalls::accepts(number)
            && self.tid != 1 && self.family.pid() == 1
            && !self.tasks.reschedule && !self.family.rotate
            && self.exit.is_none() && self.tasks.exiting.is_none()
            && self.tasks.wait.is_none() && self.local.ready_signals() == 0
            && !self.should_pause()
            && self.expires.is_none_or(|limit| Instant::now() < limit)
            && self.display.as_deref().is_some_and(|d| d.allow_batch_handoff(
                #[cfg(feature = "worker-budget")] early,
            ))
            && let Some(_main) = self.tasks.pending.iter().find(|t| t.tid == 1 && t.wait.is_none())
        {
            // Signal delivery or a wake can invalidate the leader while
            // the selected worker is in the ordinary dispatcher.
            #[cfg(feature = "worker-budget")]
            if super::wayland::SPLIT_BUDGET && early
                && (_main.was_blocked || _main.local.ready_signals() != 0)
            {
                return self.rotate(r, false);
            }
            #[cfg(feature = "batch-turn")]
            let eligible = BATCH_TURN && !_main.was_blocked && _main.local.ready_signals() == 0;
            #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
            let offer = !early && !_main.was_blocked && _main.local.ready_signals() == 0;
            self.preempt_thread(r)?;
            let worker = self.tid;
            self.schedule(r, true, false)?;
            // The deadline may have passed during selection. Only count a
            // completed handoff, never a parked or interrupted rotation.
            if !self.scheduler_parked && self.tid != worker
                && let Some(display) = self.display.as_deref_mut()
            {
                display.record_batch_handoff(#[cfg(feature = "worker-budget")] early);
                // Both paths went through the same FIFO poll. Only a
                // completed return to the same leader can carry a hint.
                #[cfg(feature = "repeat-profile")]
                if early {
                    self.launch.repeat(Repeat::Handoff);
                    if self.tid == 1 {
                        self.launch.repeat(Repeat::Leader);
                    }
                }
                #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
                if offer && self.tid == 1 {
                    self.tasks.repeat = Some(Offer {
                        worker, number, tail: batch.tail,
                        #[cfg(feature = "worker-series")]
                        continuations: 0,
                    });
                }
                #[cfg(feature = "worker-series")]
                if early && self.tid == 1 {
                    self.tasks.repeat = repeat.and_then(|key| key.continuation(number));
                }
                // No bypass of an earlier peer or of an already ready
                // second thread, including a partially retried I/O call.
                #[cfg(feature = "batch-turn")]
                if eligible && self.tid == 1 && self.tasks.next_polled.is_none() {
                    self.tasks.after_batch = Some(worker);
                }
            }
            return Ok(());
        }
        self.rotate(r, false)
    }

    pub(super) fn rotate(
        &mut self,
        r: &mut Registers,
        timer: bool,
    ) -> core::result::Result<(), String> {
        self.rotate_stopped(r, timer, false)
    }

    fn preempt_thread(&mut self, r: &mut Registers) -> core::result::Result<(), String> {
        self.interrupt_rseq(r, false)
            .map_err(|e| format!("invalid thread restart information errno={e}"))
    }

    // A pair has already completed both rseq fixups before dispatching
    // either syscall. Give both threads one turn, then resume FIFO order.
    fn rotate_stopped(
        &mut self,
        r: &mut Registers,
        timer: bool,
        paired: bool,
    ) -> core::result::Result<(), String> {
        let requested = core::mem::take(&mut self.tasks.reschedule);
        let yield_now = requested || timer;
        let forced = core::mem::take(&mut self.family.rotate);
        let mut swap = forced || (yield_now && self.family.count() != 0);
        let dead = self.exit.take().map(|code| {
            self.tasks.terminating_signal.take().unwrap_or((code & 255) << 8)
        });
        if dead.is_none() && self.tasks.exiting.take().is_none() {
            if !swap && self.tasks.wait.is_none()
                && ((!yield_now && !paired) || self.tasks.pending.is_empty())
            {
                // A single turn can follow a pair even when the other
                // thread has exited. End the interrupted sequence here,
                // before reusing the same registers on a later slice.
                #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
                if timer && !paired && self.parallel.enabled() {
                    self.preempt_thread(r)?;
                }
                return Ok(());
            }
            if timer {
                if !paired {
                    self.preempt_thread(r)?;
                }
                // A full round trip through blocked private roots would
                // select this process again. Still rotate its threads, and
                // leave explicit switches and incomplete slices alone.
                if swap
                    && !forced
                    && !requested
                    && self.tasks.wait.is_none()
                    && !self.should_pause()
                    && self.family.others_blocked_at_tick(Instant::now())
                {
                    swap = false;
                }
            }
            if !swap && self.tasks.wait.is_none() {
                // The live thread would be the last runnable candidate.
                // Leave it in place until a peer is actually selected.
                // The leader may keep one additional timer turn while
                // constructing a window. An explicit yield, a child root,
                // or a paired quantum always uses the normal queue.
                let can_extend = !cfg!(any(feature = "tools", feature = "baseline-rotation"))
                    && timer && !paired && !requested && !forced
                    && self.tid == 1 && self.family.pid() == 1 && self.display.is_some();
                return self.schedule(r, true, can_extend);
            }
            self.enqueue_current(r);
        }
        #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
        self.tasks.cancel_batch_turn();
        #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
        self.tasks.cancel_repeat();
        if dead.is_some() || swap && self.family.count() != 0 {
            self.switch_process(dead)?;
        }
        self.poll_runnable(r)
    }

    fn activate_thread(&mut self, r: &mut Registers, t: Paused) {
        self.tasks.retry_io =
            matches!(t.wait, Some(Block::LocalIo { .. } | Block::Audio { .. }));
        self.tid = t.tid;
        self.local = t.local;
        self.clear_tid = t.clear_tid;
        *r = t.regs;
    }

    fn enqueue_current(&mut self, r: &Registers) {
        #[cfg(not(feature = "tools"))]
        self.account_switch(self.tasks.wait.is_some());
        self.tasks.pending.push_back(Paused {
            regs: *r,
            tid: self.tid,
            local: core::mem::take(&mut self.local),
            clear_tid: self.clear_tid,
            was_blocked: self.tasks.wait.is_some(),
            wait: self.tasks.wait.take(),
        });
    }

    #[cfg(not(feature = "tools"))]
    fn park_waiters(&mut self) {
        self.scheduler_parked = true;
        self.waiting_for_events = true;
    }

    // A cooperative browser slice may end with every thread parked in a
    // syscall. Keep its wait record in the queue. Re-entering stale CPU
    // registers at this point would skip the pending operation.
    pub(super) fn poll_runnable(&mut self, r: &mut Registers) -> core::result::Result<(), String> {
        self.schedule(r, false, false)
    }

    fn schedule(
        &mut self,
        r: &mut Registers,
        current_ready: bool,
        can_extend: bool,
    ) -> core::result::Result<(), String> {
        self.scheduler_parked = false;
        let standard = can_extend && !self.tasks.extended;
        #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
        let worker = self.tasks.after_batch.take();
        #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
        let repeat = self.tasks.repeat.take()
            .filter(|_| can_extend && self.local.ready_signals() == 0);
        self.tasks.extended = false;
        let mut checked = 0;
        loop {
            if self.should_pause() {
                // The selection is incomplete. A runnable task may already
                // be queued, so no idle delay is justified.
                if current_ready {
                    self.enqueue_current(r);
                }
                self.scheduler_parked = true;
                return Ok(());
            }
            let now = Instant::now();
            if self.expires.is_some_and(|limit| now >= limit) {
                if current_ready {
                    self.enqueue_current(r);
                }
                return Err(super::EXECUTION_TIMEOUT.into());
            }
            if let Some(i) = self.tasks.poll(
                now,
                &mut self.events,
                &mut self.vm,
                &mut self.family,
                &self.fds,
                &self.dispositions,
            ) {
                // The selected peer may have become ready before or during
                // poll. In either case it must run before another extension.
                // The experiment requires the same sole runnable peer on
                // both ticks. Use this poll, including I/O retry readiness.
                #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
                let same_worker = can_extend && worker == Some(self.tasks.pending[i].tid)
                    && self.tasks.next_polled.is_none() && self.local.ready_signals() == 0;
                #[cfg(not(all(feature = "batch-turn", not(feature = "tools"))))]
                let same_worker = false;
                // Only a normal timer choosing the very same, continuously
                // runnable worker can preserve the offer. The usual first
                // leader extension and the subsequent FIFO poll are unchanged.
                #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
                if let Some(key) = repeat {
                    let next = &self.tasks.pending[i];
                    if key.worker == next.tid && next.wait.is_none() && !next.was_blocked
                        && next.local.ready_signals() == 0
                    {
                        self.tasks.repeat = Some(key);
                    }
                }
                if (standard || same_worker)
                    && !self.tasks.pending[i].was_blocked
                    && self.tasks.pending[i].local.ready_signals() == 0
                    && self.display.as_deref_mut().is_some_and(|d| d.take_startup_turn(!standard))
                {
                    // Preserve this worker for one more decision only
                    // after an ordinary extension. A third extension is
                    // impossible, even while both threads remain ready.
                    #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
                    if standard && same_worker {
                        self.tasks.after_batch = worker;
                    }
                    self.tasks.retry_io = false;
                    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
                    {
                        self.tasks.next_polled = Some(self.tasks.pending[i].tid);
                    }
                    self.tasks.extended = true;
                    return Ok(());
                }
                let t = self.tasks.pending.remove(i).unwrap();
                if current_ready {
                    // Reuse the slot freed by the selected peer, preserving
                    // the order of every remaining waiter. If all the other
                    // tasks were blocked, this is the next runnable TID.
                    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
                    self.tasks.next_polled.get_or_insert(self.tid);
                    self.enqueue_current(r);
                }
                self.activate_thread(r, t);
                return Ok(());
            }
            if current_ready {
                self.tasks.retry_io = false;
                return Ok(());
            }
            if self.family.count() != 0 {
                // Scan every process before idling. A peer may be needed
                // to produce an event or a pipe write for our last thread.
                if checked >= self.family.count() {
                    #[cfg(feature = "tools")]
                    {
                        std::thread::sleep(Duration::from_millis(1));
                        checked = 0;
                    }
                    #[cfg(not(feature = "tools"))]
                    {
                        self.park_waiters();
                        return Ok(());
                    }
                } else {
                    checked += 1;
                }
                self.switch_process(None)?;
                continue;
            }
            let deadline = self
                .tasks
                .pending
                .iter()
                .filter_map(|t| match t.wait {
                    Some(Block::Child(_)) => None,
                    Some(Block::Signal { deadline, .. }) => deadline,
                    Some(Block::Sleep(d)) => Some(d),
                    Some(Block::Audio { retry, .. }) => Some(retry),
                    Some(Block::Events(w)) if self.events.has_socket()
                        || self.fds.values().any(|file| file.audio_id().is_some()) => {
                        let next = now + Duration::from_millis(1);
                        Some(w.deadline.map_or(next, |v| v.min(next)))
                    }
                    Some(Block::LocalIo { fd, .. }) => self.events.timer_wake(fd, now),
                    Some(Block::Events(w)) => w.deadline.into_iter()
                        .chain(self.events.poll_wake(&self.vm, w, now)).min(),
                    Some(Block::Futex { timeout, .. } | Block::Pi { timeout, .. }) => timeout,
                    _ => None,
                })
                .chain(self.slice_deadline)
                .min()
                .ok_or_else(|| {
                    if self.trace {
                        self.tasks.trace_waiters();
                    }
                    format!(
                        "{} threads waiting without a runnable producer",
                        self.tasks.pending.len()
                    )
                })?;
            let wait = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(8));
            if !wait.is_zero() {
                #[cfg(feature = "tools")]
                std::thread::sleep(wait);
                #[cfg(not(feature = "tools"))]
                {
                    self.park_waiters();
                    return Ok(());
                }
            }
        }
    }
    pub(super) fn wait_child(&mut self, req: super::process::Wait) {
        self.tasks.wait = Some(Block::Child(req));
    }
    pub(super) fn wait_signal(&mut self, mask: u64, info: u64, deadline: Option<Instant>) {
        self.tasks.wait = Some(Block::Signal {
            mask,
            info,
            deadline,
        });
    }
    pub(super) fn wait_lock(&mut self, fd: i32, id: usize, request: super::locks::Request) {
        self.tasks.wait = Some(Block::FileLock { fd, id, request });
    }
    pub(super) fn wait_events(&mut self, wait: super::events::Waiting) {
        // A finite timeout can expire while collecting descriptor readiness.
        if wait.deadline.is_none_or(|deadline| deadline > Instant::now()) {
            self.tasks.wait = Some(Block::Events(wait));
        } else {
            self.local.finish_poll();
        }
    }
    pub(super) fn yield_thread(&mut self) {
        self.tasks.reschedule = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn poll_waits_only_for_infinite_and_unexpired_timeouts() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let epoll = [ep, p, 1, 0, 0, 0];
        for (n, mut args, index) in [
            (7, [0; 6], 2),
            (271, [0; 6], 2),
            (232, epoll, 3),
            (281, epoll, 3),
            (441, epoll, 3),
        ] {
            let timespec = matches!(n, 271 | 441);
            // Millisecond timeouts use only the signed low 32 bits.
            args[index] = if timespec { 0 } else { u64::from(u32::MAX) };
            assert_eq!(m.event_syscall(n, args), Ok(0));
            let Some(Block::Events(wait)) = m.tasks.wait.take() else {
                panic!("infinite timeout must block");
            };
            assert!(wait.deadline.is_none());

            args[index] = if timespec { p } else { 1 << 32 };
            m.vm.write(p, &[0; 16]).unwrap();
            assert_eq!(m.event_syscall(n, args), Ok(0));
            assert!(m.tasks.wait.is_none(), "zero timeout parked syscall {n}");

            args[index] = if timespec { p } else { 60_000 };
            m.vm.put(p + 8, 999_999_999).unwrap();
            assert_eq!(m.event_syscall(n, args), Ok(0));
            let Some(Block::Events(mut wait)) = m.tasks.wait.take() else {
                panic!("positive timeout must block");
            };
            assert!(wait.deadline.is_some());
            // Simulate a deadline reached during descriptor collection.
            wait.deadline = Some(Instant::now());
            m.wait_events(wait);
            assert!(m.tasks.wait.is_none());
        }
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin",
              not(any(feature = "tools", target_os = "orbita"))))]
    #[test]
    fn only_the_original_leader_fills_the_record_after_expiry() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut regs = Registers::default();
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let sibling = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        m.vm.put(p, 60).unwrap();
        assert_eq!(m.event_syscall(271, [0, 0, p, 0, 0, 0]), Ok(0));
        m.events.3.arm(true);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, sibling);
        let Some(Block::Events(wait)) = &mut m.tasks.pending[0].wait else {
            panic!("the leader must be parked");
        };
        wait.deadline = Some(Instant::now());
        m.rotate(&mut regs, true).unwrap();
        assert_eq!((m.tid, regs.rax), (1, 0));
        m.record_call(202, None);
        m.yield_thread();
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, sibling);
        m.record_call(28, Some(22));
        let text = m.startup_activity().to_string();
        assert!(text.contains(" resume=0/1/0/0/202/0"));
        assert!(!text.contains("/202/0/28/22"));
    }

    #[test]
    fn sliced_execution_keeps_a_blocked_thread_parked_until_ready() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers {
            rip: 1234,
            ..Registers::default()
        };
        m.wait_signal(1 << 9, 0, None);
        m.slice_deadline = Some(Instant::now());
        m.rotate(&mut r, false).unwrap();
        assert!(m.scheduler_parked);
        assert_eq!(m.tasks.pending.len(), 1);
        assert_eq!(m.resume(&mut r), Ok(None));
        m.tasks.notify(1, 1 << 9);
        m.slice_deadline = None;
        m.poll_runnable(&mut r).unwrap();
        assert_eq!((r.rax, r.rip), (10, 1234));
        assert!(!m.scheduler_parked);
        assert!(m.tasks.pending.is_empty());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn expired_timer_slice_preserves_runnable_order_without_an_idle_delay() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let mut r = Registers::default();
        let id = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        r.rax = id;
        m.slice_deadline = Some(Instant::now());
        m.rotate(&mut r, true).unwrap();
        assert!(m.scheduler_parked);
        assert!(!m.waiting_for_events);
        assert_eq!(m.resume(&mut r), Ok(None));
        assert_eq!(m.tasks.pending.len(), 2);

        m.slice_deadline = None;
        m.poll_runnable(&mut r).unwrap();
        assert_eq!((m.tid, r.rax), (id, 0));
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax), (1, id));
        assert!(!m.scheduler_parked);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn blocked_fork_family_is_scanned_once_per_resume_and_can_retry_io() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
        let pipe = m.vm.word(p).unwrap();
        let mut r = Registers::default();
        let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        m.wait_signal(1 << 9, 0, None);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);

        // Retry an empty pipe read without entering ring 3. Each failed
        // sweep visits exactly two processes and leaves the other active.
        r.rax = 0;
        r.rdi = pipe & u64::from(u32::MAX);
        r.rsi = p + 16;
        r.rdx = 1;
        m.tasks.retry_io = true;
        for expected in [1, child, 1] {
            assert_eq!(m.resume(&mut r), Ok(None));
            assert!(m.scheduler_parked && m.waiting_for_events);
            assert_eq!(m.family.pid(), expected);
        }
        m.expires = Some(Instant::now());
        assert_eq!(m.resume(&mut r), Err(super::super::EXECUTION_TIMEOUT.into()));
        assert!(m.scheduler_parked && !m.waiting_for_events);

        m.expires = None;
        assert_eq!(m.events.write((pipe >> 32) as i32, b"x", 1), Ok(1));
        m.poll_runnable(&mut r).unwrap();
        assert_eq!(m.family.pid(), child);
        assert!(!m.scheduler_parked);
        assert!(m.tasks.take_io_retry());
        assert!(!m.tasks.take_io_retry());
        assert_eq!(m.events.read(&mut m.vm, r.rdi as i32, r.rsi, 1), Ok(1));
        assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"x");
    }

    #[test]
    fn clone_rotates_tls_waits_for_value_and_clears_tid() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let mut r = Registers {
            fs_base: p + 64,
            rax: 56,
            ..Default::default()
        };
        assert_eq!(m.thread(&r, [0x110100, p + 8192, 0, 0, 0, 0]), Err(14));
        let flags = 0x391f00;
        let id = m.thread(&r, [flags, p + 8192, p, p, p + 128, 0]).unwrap();
        assert_eq!(m.u32_at(p), Ok(id as u32));
        assert_eq!(m.futex([p, 128, id + 1, 0, 0, 0]), Err(11));
        assert_eq!(m.futex([p, 128, id, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(r.fs_base, p + 128);
        assert_eq!(r.rax, 0);
        assert_eq!(m.tid, id);
        m.exit_thread(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(r.fs_base, p + 64);
        assert_eq!(r.rax, 0);
        assert_eq!(m.tid, 1);
        assert_eq!(m.u32_at(p), Ok(0));
    }
}
