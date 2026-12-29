//! A synchronous two-CPU turn in one Linux address space. The BSP owns
//! scheduling, resources, and syscall effects. A helper can only return
//! registers from one timer, exception, or request.
use super::{
    BSP, FIXED, Ordering, abi, context, cpu, msr, run_validated, scheduler, smp_ap, stopped,
    syscall, validated,
};
use core::sync::atomic::{AtomicBool, AtomicU64};
use orbita_arch_x86_64::{ap_user, user_timer};
use orbita_linux_abi::kernel::{PairResult, Stop};

static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
static TURN: spin::Mutex<Option<Stats>> = spin::Mutex::new(None);

/// Per-window counters. No process IDs, application buffers or borrowed
/// pointers are retained across a context switch.
#[derive(Default, Clone, Copy)]
pub(in crate::abi) struct Stats {
    attempts: u64,
    completed: u64,
    overlap: u64,
    peer_syscalls: u64,
    peer_timers: u64,
    failures: u64,
}

impl core::fmt::Display for Stats {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "attempts={} completed={} overlap={} peer_syscalls={} peer_timers={} failures={}",
            self.attempts,
            self.completed,
            self.overlap,
            self.peer_syscalls,
            self.peer_timers,
            self.failures,
        )
    }
}

/// The first-frame report is captured while the BSP still owns the turn.
pub(in crate::abi) fn current_stats() -> Stats {
    TURN.lock().unwrap_or_default()
}

impl Stats {
    fn record(&mut self, result: PairResult) {
        self.attempts += 1;
        match result {
            PairResult::Unavailable => {}
            PairResult::Failed => self.failures += 1,
            PairResult::Completed { peer, overlap, .. } => {
                self.completed += 1;
                self.overlap += u64::from(overlap);
                match peer {
                    Stop::Syscall => self.peer_syscalls += 1,
                    Stop::Timer => self.peer_timers += 1,
                    Stop::UserFault | Stop::Breakpoint => self.failures += 1,
                }
            }
        }
    }
}

pub(in crate::abi) fn resume_stats(previous: Stats) {
    *TURN.lock() = Some(previous);
}

pub(in crate::abi) fn pause_stats() -> Stats {
    TURN.lock().take().unwrap_or_default()
}

pub(super) fn active() -> bool {
    IN_FLIGHT.load(Ordering::Acquire)
}

fn workers() -> impl Iterator<Item = usize> {
    ap_user::worker_range(smp_ap::online_workers() as usize)
        .filter(|&slot| ap_user::peer_capable(slot))
}

fn eligible() -> Option<u64> {
    let root = stopped()?;
    // No user-mode changes to segment bases while these two frames run.
    const CR4_FSGSBASE: u64 = 1 << 16;
    (!FIXED.load(Ordering::Relaxed)
        && !syscall::switch_pending()
        && smp_ap::apic_id() == BSP.load(Ordering::Acquire)
        && cpu::read_cr4() & CR4_FSGSBASE == 0
        && user_timer::can_join_peer()
        && scheduler::owns_context(root)
        && scheduler::direct_context(root))
    .then_some(root)
}

pub(super) fn available() -> bool {
    eligible().is_some() && workers().next().is_some()
}

// The assigned logical CPU stays stable when both threads are runnable
// but the auxiliary hardware thread is reserved for a display operation.
struct CpuLabel(Option<u64>);

impl CpuLabel {
    const MSR: u32 = 0xc000_0103;

    fn set(id: u32) -> Self {
        Self(ap_user::has_tsc_aux().then(|| {
            // SAFETY: CPUID reports TSC_AUX, one BSP slice owns the MSR,
            // interrupts are masked, and both labels fit in its low 32 bits.
            unsafe {
                let old = msr::read(Self::MSR);
                msr::write(Self::MSR, u64::from(id));
                old
            }
        }))
    }
}

impl Drop for CpuLabel {
    fn drop(&mut self) {
        if let Some(old) = self.0 {
            // SAFETY: the trampoline returned to this same masked BSP.
            unsafe { msr::write(Self::MSR, old) }
        }
    }
}

pub(super) fn enter_on(
    regs: &mut abi::Registers,
    labels: Option<abi::linux::Linux>,
    id: u32,
) -> Option<super::kernel::Entry> {
    let root = stopped()?;
    if id > 1 || smp_ap::apic_id() != BSP.load(Ordering::Acquire) || !validated(root, regs) {
        return None;
    }
    let _label = CpuLabel::set(id);
    run_validated(root, regs, labels)
}

pub(super) fn enter_pair(
    current: &mut abi::Registers,
    _labels: Option<abi::linux::Linux>,
    peer: &mut abi::Registers,
) -> PairResult {
    let result = attempt(current, peer);
    if let Some(stats) = TURN.lock().as_mut() {
        stats.record(result);
    }
    result
}

fn attempt(current: &mut abi::Registers, peer: &mut abi::Registers) -> PairResult {
    let Some(root) = eligible() else {
        return PairResult::Unavailable;
    };
    // Sanitize copies. Even the flags in the caller's register images must
    // be identical on an unsuccessful admission.
    let (mut first, mut second) = (*current, *peer);
    if !validated(root, &mut first) || !validated(root, &mut second) {
        return PairResult::Unavailable;
    }
    let Ok(token) = NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |t| t.checked_add(1))
    else {
        return PairResult::Unavailable;
    };
    let frame = context::frame_for(root, &second);
    let bsp = smp_ap::apic_id();
    // This path has a sole writer, the current BSP. No user mappings may
    // be inspected, changed or freed until the peer leaves its private CR3.
    if IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return PairResult::Unavailable;
    }
    let Some(slot) = workers().find(|&slot| {
        // SAFETY: both images are validated against the same exclusively
        // owned, pinned root. Only register images travel to the helper.
        unsafe { ap_user::submit_peer(slot, token, &frame, second.fs_base) }
    }) else {
        IN_FLIGHT.store(false, Ordering::Release);
        return PairResult::Unavailable;
    };
    // From this point a retry is forbidden. Local replies are disabled:
    // even a clock read could otherwise write shared application memory.
    let _label = CpuLabel::set(0);
    let start = ap_user::timestamp();
    let stop = run_validated(root, &mut first, None);
    let interval = ap_user::Interval {
        cpu: bsp,
        start,
        end: ap_user::timestamp(),
    };
    // Join even after a BSP fault or cancellation. A timeout is not evidence
    // that the peer stopped or that its page-table root may be recycled.
    // SAFETY: eligible() required the BSP's sole scheduler tick. Its
    // thread has stopped with IF clear. No user entry or scheduler work
    // occurs until the accepted peer has left the shared root.
    let returned = unsafe { user_timer::join_peer(|| ap_user::collect_peer(slot, token)) };
    IN_FLIGHT.store(false, Ordering::Release);
    let Some((reason, local, bsp_time)) = stop else {
        return PairResult::Failed;
    };
    let completion = returned.completion;
    let saved = completion.frame;
    if matches!(reason, Stop::UserFault | Stop::Breakpoint)
        || stopped() != Some(root)
        || saved.cr3 != root
        || completion.interval.cpu == bsp
        || saved.rip >= 1 << 47
        || saved.rsp >= 1 << 47
        || first.fs_base != current.fs_base
        || returned.fs_base != second.fs_base
    {
        return PairResult::Failed;
    }
    let peer_stop = match completion.reason {
        ap_user::Stop::Request => Stop::Syscall,
        ap_user::Stop::Preempted => Stop::Timer,
        ap_user::Stop::Serviced | ap_user::Stop::Fault => return PairResult::Failed,
    };
    *current = first;
    *peer = context::registers(saved, returned.fs_base);
    PairResult::Completed {
        current: reason,
        local: super::LocalCalls::count(local),
        peer: peer_stop,
        overlap: interval.overlap(completion.interval) != 0,
        cpu: [bsp_time, super::kernel::CpuTime {
            // No local replies and no syscall service on the peer.
            user_ns: crate::gui::tsc_ns(completion.interval.end.saturating_sub(completion.interval.start)),
            system_ns: 0,
        }],
    }
}
