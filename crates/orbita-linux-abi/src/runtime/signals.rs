//! Linux x86-64 user signals for the current runtime. Dispositions are
//! process-wide. Masks, names, signal stacks and pending signals follow a
//! thread across timer rotations. No host or unrelated process is addressed.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Machine, Memory, Registers, Result, process::Family};

mod fpstate;
mod queued;

const KILL: u64 = 9;
const STOP: u64 = 19;
const SA_NOCLDWAIT: u64 = 2;
const IMMUTABLE: u64 = (1 << (KILL - 1)) | (1 << (STOP - 1));
const ONSTACK: u64 = 0x0800_0000;
const NODEFER: u64 = 0x4000_0000;
const RESET: u64 = 0x8000_0000;
const DISABLE: u64 = 2;
const AUTO: u64 = 1 << 31;
// ucontext starts *after* the restorer. Only the first word of the libc
// sigset is used by the kernel, but handlers may overwrite all 128 bytes.
const UC_SIGMASK: usize = 296;
const SIGMASK: usize = 8 + UC_SIGMASK;
// Align relative to ucontext, leaving RSP % 16 == 8 when fpregs is 64-byte
// aligned. Linux supplies the address through mcontext.fpregs independently
// of the storage libc uses for getcontext's __fpregs_mem.
const FP: usize = 8 + (UC_SIGMASK + 128).next_multiple_of(16);
const UC_FP_XSTATE: u64 = 1;
const RED_ZONE: u64 = 128;
const MAX_FRAME: usize = FP + fpstate::space(true) + 128;
const MINSIGSTKSZ: u64 = 2048;
// Include worst-case alignment loss and room for the handler's red zone.
const _: () = assert!(MAX_FRAME as u64 + 63 + RED_ZONE <= MINSIGSTKSZ);
const PR_SET_NO_NEW_PRIVS: u32 = 38;
const PR_GET_NO_NEW_PRIVS: u32 = 39;
const PR_SET_VMA: u32 = 0x5356_4d41;
const PR_SET_VMA_ANON_NAME: u64 = 0;

#[derive(Default, Clone, Copy)]
pub(super) struct Action {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

impl Action {
    // A blocked SIGCHLD remains observable under SIG_DFL, including
    // SA_NOCLDWAIT. Only explicit SIG_IGN suppresses the notification.
    // Returns whether the parent can collect the status through wait.
    pub(super) fn report_child_exit(
        self,
        tasks: &mut super::tasks::Tasks,
        pid: u64,
        status: i32,
    ) -> bool {
        if self.handler == 1 {
            return false;
        }
        tasks.child_exit(pid, status);
        self.flags & SA_NOCLDWAIT == 0
    }

    fn ignored(self, signal: u64) -> bool {
        self.handler == 1 || self.handler == 0 && matches!(signal, 17 | 18 | 23 | 28)
    }

    pub(super) fn after_exec(&mut self) {
        // Both exec and CLONE_CLEAR_SIGHAND keep SIG_IGN. Flags, the
        // restorer and the per-action mask belong to the old image.
        *self = Self { handler: u64::from(self.handler == 1), ..Self::default() };
    }
}

#[derive(Clone, Copy, Default)]
struct Alt {
    base: u64,
    size: u64,
    flags: u64,
}
impl Alt {
    fn contains(self, sp: u64) -> bool {
        self.size > 0 && sp > self.base && sp <= self.base + self.size
    }
    fn bytes(self, sp: u64) -> [u8; 24] {
        let flags = if self.size == 0 {
            DISABLE
        } else {
            self.flags | u64::from(self.contains(sp))
        };
        let mut bytes = [0; 24];
        bytes[..8].copy_from_slice(&self.base.to_le_bytes());
        bytes[8..16].copy_from_slice(&flags.to_le_bytes());
        bytes[16..].copy_from_slice(&self.size.to_le_bytes());
        bytes
    }
}

#[derive(Default)]
pub(super) struct Local {
    #[cfg(not(feature = "tools"))]
    pub(super) usage: super::process::usage::Counts,
    pub(super) name: [u8; 16],
    pub(super) robust_head: u64,
    pub(super) rseq: Option<super::tasks::Registration>,
    // A stable Linux CPU number, independent of the executing APIC ID.
    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
    pub(super) cpu: u32,
    pub(super) private: super::capabilities::Private,
    // Both exec paths discard namespace credentials and keep the fixed
    // kernel IDs. Preserve the irrevocable promise
    // across exec and copy it by value on thread creation and fork.
    pub(super) no_new_privs: bool,
    #[cfg(not(feature = "tools"))]
    pub(super) filters: super::seccomp::Filters,
    #[cfg(not(feature = "tools"))]
    pub(super) seccomp_trap: Option<super::seccomp::Trap>,
    mask: u64,
    // ppoll/epoll_pwait may be interrupted in a different scheduling
    // slice. The original mask belongs to this thread, even while parked.
    poll_restore: Option<u64>,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(super) display_readers: super::unix::observed::Readers,
    pending: u64,
    // At most one entry per pending standard signal. The first sender
    // survives coalescing just as the first SIGCHLD status does.
    senders: Vec<(u64, u64)>,
    queued: Vec<[u8; 128]>,
    child_status: Option<(u64, i32)>,
    alt: Alt,
    // Only a frame emitted by this runtime may be popped.
    frames: Vec<(u64, Alt)>,
    // Bit i identifies the ith of at most 32 live user frames. Forked
    // frames can be restored by the child but only the original thread
    // may count that return. child() resets these bits on fork and exec.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    breakpoint_frames: u32,
}
impl Local {
    pub(super) fn cpu_id(&self) -> u32 {
        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
        return self.cpu;
        #[cfg(any(not(feature = "parallel-quantum"), feature = "tools"))]
        0
    }

    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
    pub(super) fn pair_ready(&self) -> bool {
        self.pending == 0 && self.frames.is_empty() && !self.filters.active()
    }

    // Pending signals survive a successful exec. User frames, altstack,
    // rseq and TLS still belong to the discarded image.
    pub(super) fn keep_pending(&mut self, old: Self) {
        self.pending = old.pending;
        self.senders = old.senders;
        self.queued = old.queued;
        self.child_status = old.child_status;
    }

    pub(super) fn forked(&self) -> Self {
        Self {
            #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
            cpu: self.cpu,
            alt: self.alt,
            frames: self.frames.clone(),
            ..self.child()
        }
    }
    pub(super) fn child(&self) -> Self {
        Self {
            name: self.name,
            private: self.private.inherited(),
            no_new_privs: self.no_new_privs,
            #[cfg(not(feature = "tools"))]
            filters: self.filters.clone(),
            mask: self.mask,
            ..Default::default()
        }
    }
    pub(super) fn ready_signals(&self) -> u64 {
        self.pending & !self.mask
    }

    pub(super) fn poll_interrupted(
        &mut self,
        temporary: Option<u64>,
        actions: &[Action; 64],
    ) -> bool {
        if let Some(mask) = temporary {
            self.poll_restore = Some(self.mask);
            self.mask = mask & !IMMUTABLE;
        }
        let mut ready = self.ready_signals();
        while ready != 0 {
            let i = ready.trailing_zeros();
            if !actions[i as usize].ignored(u64::from(i) + 1) {
                return true;
            }
            ready &= ready - 1;
        }
        false
    }

    pub(super) fn finish_poll(&mut self) {
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
        { self.display_readers = Default::default(); }
        if let Some(mask) = self.poll_restore.take() {
            self.mask = mask;
        }
    }

    pub(super) fn unmasked(&self, bit: u64) -> bool {
        self.mask & bit == 0
    }

    pub(super) fn record_sender(&mut self, bit: u64, pid: u64) {
        if self.pending & bit == 0 {
            self.senders.push((bit, pid));
        }
    }

    pub(super) fn queue(&mut self, bit: u64) -> bool {
        self.pending |= bit;
        self.mask & bit == 0
    }

    pub(super) fn child_exit(&mut self, pid: u64, status: i32) {
        // Standard signals coalesce. Keep the first unconsumed siginfo.
        if self.pending & (1 << 16) == 0 {
            self.child_status = Some((pid, status));
            self.queue(1 << 16);
        }
    }

    // A synchronous syscall trap precedes queued signals. Keep an
    // independently queued SIGSYS intact, including its sender.
    fn next_delivery(&mut self, family: &Family) -> Option<(usize, [u8; 128], Option<u64>)> {
        #[cfg(not(feature = "tools"))]
        if let Some(trap) = self.seccomp_trap.take() {
            return Some(trap.into_signal());
        }
        let ready = self.ready_signals();
        if ready == 0 {
            return None;
        }
        let i = ready.trailing_zeros() as usize;
        let sig = i as u64 + 1;
        let info = self.info(sig, family);
        self.clear(sig);
        Some((i, info, None))
    }

    fn info(&self, sig: u64, family: &Family) -> [u8; 128] {
        if let Some(info) = self.queued_info(sig) {
            return *info;
        }
        let pid = family.local_pid();
        let bit = 1 << (sig - 1);
        let sender = self.senders.iter().find(|(b, _)| *b == bit).map_or(pid, |(_, p)| *p);
        Self::encode_info(sig, sender, family.userns().uid(), self.child_status)
    }

    pub(super) fn exit_info(pid: u64, status: i32, uid: u32) -> [u8; 128] {
        Self::encode_info(17, pid, uid, Some((pid, status)))
    }

    fn encode_info(sig: u64, pid: u64, uid: u32, child_status: Option<(u64, i32)>) -> [u8; 128] {
        let mut data = [0; 128];
        data[..4].copy_from_slice(&(sig as u32).to_le_bytes());
        let sender = if sig == 17
            && let Some((child, status)) = child_status
        {
            let signal = status & 0x7f;
            let (code, value) = if signal == 0 {
                (1u32, (status >> 8) & 255) // CLD_EXITED
            } else {
                (2u32, signal) // CLD_KILLED
            };
            data[8..12].copy_from_slice(&code.to_le_bytes());
            data[24..28].copy_from_slice(&value.to_le_bytes());
            child
        } else {
            pid
        };
        data[16..20].copy_from_slice(&(sender as u32).to_le_bytes());
        data[20..24].copy_from_slice(&uid.to_le_bytes());
        data
    }

    fn clear(&mut self, sig: u64) {
        let bit = 1 << (sig - 1);
        self.pending &= !bit;
        self.remove_info(sig);
        self.senders.retain(|(b, _)| *b != bit);
        if sig == 17 {
            self.child_status = None;
        }
    }

    pub(super) fn consume(
        &mut self,
        mask: u64,
        info: u64,
        family: &Family,
        vm: &mut Memory,
    ) -> Result<Option<u64>> {
        let ready = self.pending & mask;
        if ready == 0 {
            return Ok(None);
        }
        let sig = u64::from(ready.trailing_zeros()) + 1;
        if info != 0 {
            vm.write(info, &self.info(sig, family))?;
        }
        self.clear(sig);
        Ok(Some(sig))
    }
    pub(super) fn set_name(&mut self, bytes: &[u8]) {
        self.name.fill(0);
        let n = 15.min(bytes.len());
        self.name[..n].copy_from_slice(&bytes[..n]);
    }
}

fn bit(sig: u64) -> Result<u64> {
    if !(1..=64).contains(&sig) {
        return Err(22);
    }
    Ok(1 << (sig - 1))
}

impl Machine<'_> {
    // Observe the selected thread only. A disposition is not evidence
    // of actual signal delivery. Never include a user handler address.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn trap_status(&self) -> (&'static str, &'static str) {
        const SIGTRAP: usize = 5;
        let action = match self.dispositions[SIGTRAP - 1].handler {
            0 => "Default",
            1 => "Ignored",
            _ => "Handler",
        };
        let blocked = self.local.mask & (1 << (SIGTRAP - 1)) != 0;
        (action, if blocked { "Blocked" } else { "Unblocked" })
    }

    pub(super) fn signal_call(
        &mut self,
        r: &mut Registers,
        [a, b, c, d, e, _]: [u64; 6],
    ) -> Result<u64> {
        let vm = &mut self.vm;
        match r.rax {
            13 if d == 8 => {
                let sig = bit(a)?;
                // A null act queries the current disposition. These
                // signals can never be blocked, handled or ignored.
                if b != 0 && sig & IMMUTABLE != 0 {
                    return Err(22);
                }
                let cur = &mut self.dispositions[a as usize - 1];
                let new = if b == 0 {
                    None
                } else {
                    vm.readable(b, 32)?;
                    Some(Action {
                        handler: vm.word(b)?,
                        flags: vm.word(b + 8)?,
                        restorer: vm.word(b + 16)?,
                        mask: vm.word(b + 24)? & !IMMUTABLE,
                    })
                };
                if c != 0 {
                    vm.writable(c, 32)?;
                    for (i, w) in [cur.handler, cur.flags, cur.restorer, cur.mask]
                        .into_iter()
                        .enumerate()
                    {
                        vm.put(c + i as u64 * 8, w)?;
                    }
                }
                if let Some(new) = new {
                    *cur = new;
                }
            }
            14 if d == 8 => {
                let mask = self.local.mask;
                let updated = if b == 0 {
                    mask
                } else {
                    let bits = vm.word(b)?;
                    match a {
                        0 => mask | bits,
                        1 => mask & !bits,
                        2 => bits,
                        _ => return Err(22),
                    }
                };
                if c != 0 {
                    vm.put(c, mask)?;
                }
                self.local.mask = updated & !IMMUTABLE;
            }
            127 if b == 8 => vm.put(a, self.local.pending & self.local.mask)?,
            128 if d == 8 => {
                let mask = vm.word(a)? & !IMMUTABLE;
                if c != 0 {
                    vm.readable(c, 16)?;
                }
                let deadline = if c == 0 {
                    None
                } else {
                    Some(self.deadline(c, false, false)?)
                };
                if let Some(sig) = self
                    .local
                    .consume(mask, b, &self.family, &mut self.vm)?
                {
                    return Ok(sig);
                }
                if deadline.is_some_and(|d| crate::time::Instant::now() >= d) {
                    return Err(11);
                }
                self.wait_signal(mask, b, deadline);
            }
            131 => {
                let old = self.local.alt;
                let new = if a == 0 {
                    old
                } else {
                    if old.contains(r.rsp) {
                        return Err(1);
                    }
                    vm.readable(a, 24)?;
                    let flags = vm.word(a + 8)? & 0xffff_ffff;
                    match flags {
                        DISABLE => Alt::default(),
                        0 | AUTO => {
                            let base = vm.word(a)?;
                            let size = vm.word(a + 16)?;
                            if size < MINSIGSTKSZ {
                                return Err(12);
                            }
                            base.checked_add(size).ok_or(22)?;
                            Alt { base, size, flags }
                        }
                        _ => return Err(22),
                    }
                };
                if b != 0 {
                    vm.write(b, &old.bytes(r.rsp))?;
                }
                self.local.alt = new;
            }
            157 if matches!(a as u32, 23 | 24 | 47) => {
                return super::capabilities::prctl(a as u32, b, c, d, e);
            }
            157 if a as u32 == PR_SET_VMA && b == PR_SET_VMA_ANON_NAME => {
                return vm.name_anonymous(c, d, e);
            }
            157 if a == 15 => {
                let mut name = [0; 16];
                for (i, byte) in name[..15].iter_mut().enumerate() {
                    vm.copy_out(
                        b.checked_add(i as u64).ok_or(14)?,
                        core::slice::from_mut(byte),
                    )?;
                    if *byte == 0 {
                        break;
                    }
                }
                self.local.name = name;
            }
            157 if a == 16 => vm.write(b, &self.local.name)?,
            157 if a as u32 == PR_SET_NO_NEW_PRIVS && [b, c, d, e] == [1, 0, 0, 0] => {
                self.local.no_new_privs = true;
            }
            157 if a as u32 == PR_GET_NO_NEW_PRIVS && [b, c, d, e] == [0; 4] => {
                return Ok(u64::from(self.local.no_new_privs));
            }
            15 => return self.return_signal(r),
            297 => return self.queue_info(a, b, c, d),
            62 | 200 | 234 => {
                let (tid, sig) = match r.rax {
                    62 if a == 0 || a == self.family.local_pid() => (self.tid, b),
                    62 if a <= i32::MAX as u64 => {
                        if b > 64 { return Err(22); }
                        let uid = self.family.userns().uid();
                        let (tasks, dispositions, caller) = self.family.direct_child(a)?;
                        if b == 0 { return Ok(0); }
                        if b == STOP { return Err(95); }
                        let handler = dispositions[b as usize - 1].handler;
                        // A direct parent outside the child's PID namespace
                        // can only force SIGKILL. Stop isn't implemented.
                        if caller == 0 && b != KILL && handler == 0 {
                            return Ok(0);
                        }
                        if handler == 1 || (handler == 0 && matches!(b, 17 | 18 | 23 | 28)) {
                            return Ok(0);
                        }
                        tasks.signal_from_parent(bit(b)?, caller, uid)?;
                        self.family.rotate = true;
                        return Ok(0);
                    }
                    200 => (a, b),
                    234 if a == self.family.local_pid() => (b, c),
                    _ => return Err(3),
                };
                if sig > 64 {
                    return Err(22);
                }
                if tid != self.tid && !self.tasks.exists(tid) {
                    return Err(3);
                }
                if sig == 0 {
                    return Ok(0);
                }
                if sig == STOP {
                    return Err(95);
                }
                if sig == KILL {
                    self.terminate_signal(KILL);
                    return Ok(0);
                }
                if self.dispositions[sig as usize - 1].handler == 1 {
                    return Ok(0);
                }
                if sig >= 32 {
                    return self.post_info(tid, sig, &Local::regular_info(sig, &self.family));
                }
                if tid == self.tid {
                    self.local.queue(bit(sig)?);
                } else {
                    self.tasks.notify(tid, bit(sig)?);
                }
            }
            _ => return Err(22),
        }
        Ok(0)
    }

    /// Deliver one captured BSP breakpoint to this thread. Never read
    /// instruction bytes, adjust RIP, requeue this event or dispatch RAX.
    #[cfg(not(feature = "tools"))]
    #[cold]
    pub(super) fn breakpoint(&mut self, r: &mut Registers) {
        #[cfg(feature = "syscall-tail")]
        self.note_breakpoint();
        if self.deliver_pending(r, true).is_err() {
            self.terminate_signal(11);
        }
        #[cfg(feature = "syscall-tail")]
        if let Some(stats) = &mut self.metrics {
            match self.exit {
                Some(133) => stats.breakpoints.terminated += 1,
                Some(_) => stats.breakpoints.invalid += 1,
                None => {
                    self.local.breakpoint_frames |= 1 << (self.local.frames.len() - 1);
                    stats.breakpoints.frames += 1;
                }
            }
        }
    }

    /// Dispatch a queued user signal between stops. CPU faults stay under
    /// the kernel's process termination policy.
    pub(super) fn deliver(&mut self, r: &mut Registers) -> Result<()> {
        // A failed frame write may not resume a denied syscall. Contain
        // the fault in the offending process, including after a fork.
        #[cfg(not(feature = "tools"))]
        if self.local.seccomp_trap.is_some() {
            if self.deliver_pending(r, false).is_err() {
                self.terminate_signal(11);
            }
            return Ok(());
        }
        // Keep the frame buffer off the normal syscall and timer paths.
        if self.local.ready_signals() == 0 {
            self.local.finish_poll();
            if self.local.ready_signals() == 0 {
                return Ok(());
            }
        }
        self.deliver_pending(r, false)
    }

    #[cold]
    fn deliver_pending(&mut self, r: &mut Registers, breakpoint: bool) -> Result<()> {
        loop {
            let next = if breakpoint {
                // x86-64 user INT3 reports SI_KERNEL with a null si_addr.
                // A queued SIGTRAP and its sender remain independent.
                const SIGTRAP: usize = 5;
                let mut info = [0; 128];
                info[..4].copy_from_slice(&(SIGTRAP as i32).to_le_bytes());
                info[8..12].copy_from_slice(&128i32.to_le_bytes());
                Some((SIGTRAP - 1, info, None))
            } else {
                self.local.next_delivery(&self.family)
            };
            let Some((i, info, trapped)) = next else {
                // A disposition may have become ignored between wakeup
                // and delivery. In that case there is no sigreturn frame.
                self.local.finish_poll();
                if self.local.ready_signals() != 0 {
                    continue;
                }
                return Ok(());
            };
            let sig = i as u64 + 1;
            let act = self.dispositions[i];
            if (breakpoint || trapped.is_some())
                && (act.handler <= 1 || !self.local.unmasked(1 << i))
            {
                self.terminate_signal(sig);
                return Ok(());
            }
            if let Some(nr) = trapped {
                r.rax = nr;
            }
            if act.ignored(sig) {
                continue;
            }
            if act.handler == 0 {
                self.terminate_signal(sig);
                return Ok(());
            }
            self.interrupt_rseq(r, true)?;
            let alt = self.local.alt;
            let switch = act.flags & ONSTACK != 0 && alt.size > 0 && !alt.contains(r.rsp);
            let top = if switch {
                alt.base + alt.size
            } else {
                r.rsp.checked_sub(RED_ZONE).ok_or(14)?
            };
            let info_at = FP + fpstate::space(self.avx);
            let size = info_at + info.len();
            let fp = top.checked_sub((size - FP) as u64).ok_or(14)? & !63;
            let sp = fp.checked_sub(FP as u64).ok_or(14)?;
            // SS_AUTODISARM permits switching stacks, but while an outer
            // handler is still using that stack its lower bound applies.
            if ((switch || alt.contains(r.rsp)) && sp < alt.base)
                || (!switch && self.local.frames.iter().any(|(_, old)| {
                    old.flags == AUTO && old.contains(r.rsp) && sp < old.base
                }))
            {
                return Err(14);
            }
            if self.local.frames.len() >= 32 {
                return Err(12);
            }
            let vm = &mut self.vm;
            vm.readable(act.handler, 1)?;
            vm.readable(act.restorer, 1)?;
            // Build a complete zero-padded frame before the checked write.
            // siginfo follows the entire fpregs image including any MAGIC2.
            // Linux restores the pre-poll mask from ucontext. The handler
            // itself runs under the temporary mask plus its own action mask.
            let saved_mask = self.local.poll_restore.take().unwrap_or(self.local.mask);
            let mut frame = [0; MAX_FRAME];
            frame[..8].copy_from_slice(&act.restorer.to_le_bytes());
            // ucontext starts after the restorer, gregset after uc_stack.
            if self.avx {
                frame[8..16].copy_from_slice(&UC_FP_XSTATE.to_le_bytes());
            }
            frame[24..48].copy_from_slice(&alt.bytes(r.rsp));
            let words = [
                r.r8,
                r.r9,
                r.r10,
                r.r11,
                r.r12,
                r.r13,
                r.r14,
                r.r15,
                r.rdi,
                r.rsi,
                r.rbp,
                r.rbx,
                r.rdx,
                r.rax,
                r.rcx,
                r.rsp,
                r.rip,
                r.rflags,
                0x2b,
                0,
                if breakpoint { 3 } else { 0 }, // REG_TRAPNO
                saved_mask,
                0,
                fp,
            ];
            for (slot, w) in frame[48..].chunks_exact_mut(8).zip(words) {
                slot.copy_from_slice(&w.to_le_bytes());
            }
            frame[SIGMASK..SIGMASK + 8].copy_from_slice(&saved_mask.to_le_bytes());
            fpstate::save(&mut frame[FP..info_at], r, self.avx);
            frame[info_at..size].copy_from_slice(&info);
            vm.write(sp, &frame[..size])?;
            self.local.frames.push((sp + 8, alt));
            if switch && alt.flags == AUTO {
                self.local.alt = Alt::default();
            }
            self.local.mask |= act.mask;
            if act.flags & NODEFER == 0 {
                self.local.mask |= 1 << i;
            }
            if act.flags & RESET != 0 {
                self.dispositions[i] = Action::default();
            }
            r.rip = act.handler;
            r.rsp = sp;
            r.rdi = sig;
            r.rsi = sp + info_at as u64;
            r.rdx = sp + 8;
            r.rax = 0;
            r.rflags &= !0x400;
            fpstate::reset(r);
            return Ok(());
        }
    }

    fn return_signal(&mut self, r: &mut Registers) -> Result<u64> {
        let (frame, alt) = self.local.frames.last().copied().ok_or(14)?;
        if frame != r.rsp {
            return Err(14);
        }
        let mut words = [0; 18];
        for (i, w) in words.iter_mut().enumerate() {
            *w = self.vm.word(frame + 40 + i as u64 * 8)?;
        }
        let mut saved = *r;
        [
            saved.r8,
            saved.r9,
            saved.r10,
            saved.r11,
            saved.r12,
            saved.r13,
            saved.r14,
            saved.r15,
            saved.rdi,
            saved.rsi,
            saved.rbp,
            saved.rbx,
            saved.rdx,
            saved.rax,
            saved.rcx,
            saved.rsp,
            saved.rip,
            saved.rflags,
        ] = words;
        let addr = self.vm.word(frame + 40 + 23 * 8)?;
        fpstate::restore(&self.vm, addr, &mut saved, self.avx)?;
        let mask = self.vm.word(frame + UC_SIGMASK as u64)?;
        if !saved.sanitize() {
            return Err(14);
        }
        self.local.frames.pop();
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        {
            let bit = 1 << self.local.frames.len();
            if self.local.breakpoint_frames & bit != 0 {
                self.local.breakpoint_frames &= !bit;
                if let Some(stats) = &mut self.metrics {
                    stats.breakpoints.restored += 1;
                }
            }
        }
        self.local.mask = mask & !IMMUTABLE;
        self.local.alt = alt;
        *r = saved;
        Ok(r.rax)
    }
}

#[cfg(all(test, not(feature = "tools")))]
mod breakpoint;
#[cfg(test)]
mod no_new_privs;

#[cfg(test)]
mod xstate;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    fn call(m: &mut Machine, r: &mut Registers, n: u64, args: [u64; 4]) -> Result<u64> {
        r.rax = n;
        let [a, b, c, d] = args;
        m.signal_call(r, [a, b, c, d, 0, 0])
    }

    #[test]
    fn parent_termination_marks_waitid_and_wait4_as_signalled() {
        for sig in [9, 15] {
            let mut fs = Store::new();
            let mut m = Machine::new(&mut fs, false);
            let mut r = Registers::default();
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(call(&mut m, &mut r, 62, [child, 0, 0, 0]), Ok(0));
            assert_eq!(call(&mut m, &mut r, 62, [child, 65, 0, 0]), Err(22));
            assert_eq!(call(&mut m, &mut r, 62, [child, STOP, 0, 0]), Err(95));
            assert_eq!(call(&mut m, &mut r, 62, [child, sig, 0, 0]), Ok(0));
            assert_eq!(m.exit, None);
            m.rotate(&mut r, false).unwrap();
            assert_eq!(m.family.pid(), child);
            m.deliver(&mut r).unwrap();
            assert_eq!(m.exit, Some(128 + sig as i32));
            m.rotate(&mut r, false).unwrap();
            assert_eq!(m.family.pid(), 1);
            assert_eq!(m.waitid([1, child, p, 4 | 0x1000000, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(p + 8), Ok(2));
            assert_eq!(m.vm.word(p + 16), Ok(child | 1000 << 32));
            assert_eq!(m.vm.word(p + 24), Ok(sig));
            assert_eq!(m.wait4([child, p + 128, 0, 0, 0, 0]), Ok(child));
            assert_eq!(m.vm.word(p + 128), Ok(sig));
            assert_eq!(call(&mut m, &mut r, 62, [child, 0, 0, 0]), Err(3));
        }
    }

    #[test]
    fn immutable_actions_allow_queries_but_never_replacements() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for sig in [KILL, STOP] {
            m.vm.write(p, &[0xa5; 32]).unwrap();
            m.vm.put(p + 64, 1).unwrap();
            assert_eq!(call(&mut m, &mut r, 13, [sig, p + 64, p, 8]), Err(22));
            assert_eq!(m.vm.read(p, 32).unwrap(), [0xa5; 32]);
            assert_eq!(call(&mut m, &mut r, 13, [sig, 0, 0, 8]), Ok(0));
            assert_eq!(call(&mut m, &mut r, 13, [sig, 0, p, 8]), Ok(0));
            assert_eq!(m.vm.read(p, 32).unwrap(), [0; 32]);
            assert_eq!(call(&mut m, &mut r, 13, [sig, 0, 1, 8]), Err(14));
            assert_eq!(call(&mut m, &mut r, 13, [sig, 0, p, 4]), Err(22));
            assert_eq!(m.dispositions[sig as usize - 1].handler, 0);
        }
        for sig in [0, 65] {
            assert_eq!(call(&mut m, &mut r, 13, [sig, 0, p, 8]), Err(22));
        }
    }

    #[test]
    fn child_signal_preserves_sender_masks_and_process_boundaries() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.local.mask = 1 << 9;
        m.dispositions[11].handler = 1;
        let sibling = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        for sig in [12, 10, 10] {
            call(&mut m, &mut r, 62, [child, sig, 0, 0]).unwrap();
        }
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);
        m.deliver(&mut r).unwrap();
        assert_eq!(m.exit, None);
        assert_eq!(m.local.pending, 1 << 9);
        assert_eq!(m.local.senders.len(), 1);
        assert_eq!(m.local.consume(1 << 9, p, &m.family, &mut m.vm), Ok(Some(10)));
        assert_eq!(m.vm.word(p + 16), Ok(1 | 1000 << 32));
        assert!(m.local.senders.is_empty());
        for target in [1, sibling, 100000, u64::MAX] {
            assert_eq!(call(&mut m, &mut r, 62, [target, 15, 0, 0]), Err(3));
        }
    }

    #[test]
    fn zero_wait_consumes_only_a_matching_signal_and_preserves_child_status() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 1 << 16).unwrap();
        call(&mut m, &mut r, 14, [0, p, 0, 8]).unwrap();
        assert_eq!(call(&mut m, &mut r, 128, [p, p + 32, p + 8, 8]), Err(11));
        m.local.child_exit(123, 7 << 8);
        m.local.child_exit(456, 5 << 8);
        m.local.queue(1 << 9);
        assert_eq!(call(&mut m, &mut r, 128, [p, 1, p + 8, 8]), Err(14));
        assert_eq!(call(&mut m, &mut r, 128, [p, p + 32, p + 8, 8]), Ok(17));
        assert_eq!(m.vm.word(p + 32), Ok(17));
        assert_eq!(m.vm.word(p + 40), Ok(1));
        assert_eq!(m.vm.word(p + 48), Ok(123 | 1000 << 32));
        assert_eq!(m.vm.word(p + 56), Ok(7));
        assert_eq!(m.local.pending, 1 << 9);
        m.vm.put(p + 16, 1_000_000_000).unwrap();
        assert_eq!(call(&mut m, &mut r, 128, [p, 0, p + 8, 8]), Err(22));
        assert_eq!(call(&mut m, &mut r, 128, [p, 0, 0, 4]), Err(22));
    }

    #[test]
    fn blocked_signal_wait_releases_the_cpu_until_a_sibling_notifies() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 1 << 9).unwrap();
        call(&mut m, &mut r, 14, [0, p, 0, 8]).unwrap();
        let worker = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, &mut r, 128, [p, p + 64, 0, 8]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, worker);
        call(&mut m, &mut r, 234, [1, 1, 10, 0]).unwrap();
        m.exit_thread(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, 1);
        assert_eq!(r.rax, 10);
        assert_eq!(m.local.pending, 0);
        assert_eq!(m.vm.word(p + 64), Ok(10));
        assert_eq!(m.vm.word(p + 80), Ok(1 | 1000 << 32));
    }

    #[test]
    fn unsupported_namespace_flags_cannot_publish_a_child() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        for bit in [17, 25, 26, 27, 29, 30] {
            let mut regs = Registers {
                rax: 56,
                ..Registers::default()
            };
            assert_eq!(
                m.syscall(&mut regs, [17 | (1 << bit), 0, 0, 0, 0, 0]),
                Err(22)
            );
        }
        assert_eq!(m.family.count(), 0);
    }
    #[cfg(all(feature = "stack-pages", not(any(feature = "tools", target_os = "orbita"))))]
    #[test]
    fn signal_frame_can_enter_a_missing_stack_page_and_return_to_the_original_context() {
        use crate::{memory::PAGE, stack::SIZE};
        let mut fs = Store::new();
        let mut machine = Machine::new(&mut fs, false);
        let low = machine.vm.allocate(SIZE + 2 * PAGE, PAGE, 0).unwrap() + PAGE;
        machine.vm.reserve_stack(low, 512).unwrap();
        let p = machine.vm.allocate(PAGE, PAGE, 3).unwrap();
        let edge = machine.vm.stack_range().unwrap().end;
        let mut regs = Registers {
            rsp: edge + 16,
            rip: p + 0x400,
            rdi: 123,
            ..Default::default()
        };
        machine.vm.put(p, p + 0x200).unwrap();
        machine.vm.put(p + 16, p + 0x210).unwrap();
        call(&mut machine, &mut regs, 13, [10, p, 0, 8]).unwrap();
        call(&mut machine, &mut regs, 234, [1, 1, 10, 0]).unwrap();
        regs.rax = 0x1234;
        machine.deliver(&mut regs).unwrap();
        assert!(regs.rsp < edge);
        assert_eq!(regs.rdi, 10);
        assert_eq!(machine.vm.word(regs.rsp).unwrap(), p + 0x210);
        assert!(machine.vm.stack_range().unwrap().end <= regs.rsp);
        regs.rsp += 8;
        assert_eq!(call(&mut machine, &mut regs, 15, [0; 4]), Ok(0x1234));
        assert_eq!((regs.rdi, regs.rip, regs.rsp), (123, p + 0x400, edge + 16));
    }

    #[test]
    fn masked_raise_uses_signal_stack_and_sigreturn_restores_changed_context() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(0x6000, 4096, 3).unwrap();
        let mut r = Registers {
            rsp: p + 0x6000,
            rip: p + 0x400,
            rdi: 123,
            ..Default::default()
        };
        m.vm.put(p, p + 0x1000).unwrap();
        m.vm.put(p + 16, 0x2000).unwrap();
        call(&mut m, &mut r, 131, [p, 0, 0, 0]).unwrap();
        m.vm.put(p, p + 0x200).unwrap();
        m.vm.put(p + 8, ONSTACK | RESET).unwrap();
        m.vm.put(p + 16, p + 0x210).unwrap();
        call(&mut m, &mut r, 13, [10, p, 0, 8]).unwrap();
        assert_eq!(call(&mut m, &mut r, 13, [9, p, 0, 8]), Err(22));
        m.vm.put(p, u64::MAX).unwrap();
        call(&mut m, &mut r, 14, [0, p, 0, 8]).unwrap();
        assert_eq!(m.local.mask, !IMMUTABLE);
        call(&mut m, &mut r, 234, [1, 1, 10, 0]).unwrap();
        m.deliver(&mut r).unwrap();
        assert_eq!(r.rip, p + 0x400);
        call(&mut m, &mut r, 127, [p + 8, 8, 0, 0]).unwrap();
        assert_eq!(m.vm.word(p + 8).unwrap(), 1 << 9);
        call(&mut m, &mut r, 14, [1, p, 0, 8]).unwrap();
        m.deliver(&mut r).unwrap();
        assert_eq!(r.rdi, 10);
        assert_eq!(r.rsp & 15, 8);
        assert!((p + 0x1000..p + 0x3000).contains(&r.rsp));
        assert_eq!(m.vm.word(r.rsp).unwrap(), p + 0x210);
        assert_eq!(m.vm.word(r.rsi).unwrap(), 10);
        assert_eq!(m.vm.word(r.rdx + 40 + 8 * 8).unwrap(), 123);
        assert_eq!(m.dispositions[9].handler, 0);
        m.vm.put(r.rdx + 40 + 13 * 8, 42).unwrap();
        r.rsp += 8;
        assert_eq!(call(&mut m, &mut r, 15, [0; 4]), Ok(42));
        assert_eq!(
            (r.rdi, r.rsp, r.rip, m.local.mask),
            (123, p + 0x6000, p + 0x400, 0)
        );
        assert_eq!(call(&mut m, &mut r, 15, [0; 4]), Err(14));
    }
    #[test]
    fn thread_name_terminates_at_fifteen_and_masks_are_inherited_by_value() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let mut r = Registers::default();
        m.vm.write(p, b"worker-thread-125").unwrap();
        call(&mut m, &mut r, 157, [15, p, 0, 0]).unwrap();
        call(&mut m, &mut r, 157, [16, p + 32, 0, 0]).unwrap();
        assert_eq!(m.vm.read(p + 32, 16).unwrap(), b"worker-thread-1\0");
        m.local.mask = 64;
        m.local.pending = 64;
        let mut child = m.local.child();
        m.local.mask = 0;
        child.set_name(b"other");
        assert_eq!((child.mask, child.pending), (64, 0));
        assert_ne!(child.name, m.local.name);
        assert_eq!(call(&mut m, &mut r, 200, [2, 0, 0, 0]), Err(3));
        assert_eq!(call(&mut m, &mut r, 200, [1, 0, 0, 0]), Ok(0));
    }
}

#[cfg(test)]
mod poll;
