//! BSP ring-3 process scheduler.
//!
//! The shared kernel stack is safe because switching happens only after
//! syscall dispatch or at a timer interrupt from user mode. A blocked
//! syscall is rewound for retry. Timer frames resume at the exact user PC.
//!
//! Fork clones the page tables and shares APP data until the first write.
//! A nested synchronous `spawn` (which runs inside a live parent syscall)
//! suspends the scheduler so its emulated child never touches the table.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use spin::Mutex;

use orbita_abi::{AbiStatus, nr as op};
use orbita_arch_x86_64::syscall::{self, ResumeFrame};
use orbita_arch_x86_64::user_timer;
use orbita_mm::paging::{
    DirectRoot, UserSpaceLayout,
    cow::{CowRegion, Resolution},
};
use orbita_process::process_model::{
    GroupError, SIGCONT, SIGSTOP, SignalAction, matches_selector, may_signal,
};
use orbita_process::startup::Startup;
use orbita_process::{Pid, ProcessSlot, ProcessTable, SavedUserContext, SlotState};

const MAX_PROCESSES: usize = 16;
mod heap;
#[cfg(feature = "test-sparse-tlb")]
pub(crate) use heap::fresh_tlb;
#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) use heap::prepare_private_output;
#[cfg(all(feature = "test-fork-profile", feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) use heap::fork_activity;
#[cfg(feature = "test-v2-commit-profile")]
pub(crate) use heap::{ConsoleSeal, commit_console_data};
pub(crate) use heap::commit_stack;
#[cfg(feature = "test-source-leaves")]
pub(crate) use heap::install_source_reader;
#[cfg(feature = "test-v2-fixed")]
pub(crate) use heap::prepare_console_table;
#[cfg(feature = "test-v2-image")]
pub(crate) use heap::install_console_image;
#[cfg(feature = "test-v2-buffers-profile")]
pub(crate) use heap::{begin_console_buffers, finish_console_buffers};
#[cfg(feature = "test-source-prefix")]
pub(crate) use heap::commit_shifted_image;
#[cfg(feature = "v8-runtime")]
pub(crate) use heap::{ScriptSource, seal_script_image, start_script_image};
pub(crate) use heap::{commit_image, grow_heap, isolated_pages, map_program, read_parked, user_pages};

static SCHEDULER: Mutex<Option<Scheduler>> = Mutex::new(None);
/// >0 while a synchronous nested run owns the machine (no switching).
static SUSPEND_DEPTH: AtomicU32 = AtomicU32::new(0);
static NESTED_PARENTS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Result of terminating the current process.
pub(crate) enum ExitOutcome {
    /// The scheduler does not own this process; unwind to the kernel caller.
    Root(i32),
    /// Another process was scheduled; the asm epilogue resumes it.
    Switched,
}

struct ProcessState {
    pid: Pid,
    heap: heap::PrivateHeap,
    // The running process owns the live ABI startup instead.
    startup: Option<Startup>,
    files: orbita_fs::ProcessFiles,
    timer: Option<user_timer::Registration>,
    /// User-space asynchronous signal trampoline and dedicated stack top.
    signal_entry: u64,
    signal_stack_top: u64,
    /// Interrupted user frame while the trampoline/handlers are running.
    async_frame: Option<ResumeFrame>,
    /// Per-process alarm deadline in monotonic milliseconds (0 disarmed).
    alarm_deadline_ms: u64,
}

const SIGALRM: u32 = 14;
// PROCESS_WAIT, PIPE_READ and PIPE_WRITE all use signed error returns.
const INTERRUPTED_RESULT: u64 = (-(AbiStatus::Interrupted as i64)) as u64;

pub(crate) struct Scheduler {
    table: ProcessTable,
    current: Pid,
    states: Vec<ProcessState>,
    root: u64,
    leader: Pid,
    root_result: Option<i32>,
    // Only SDK roots own 4 KiB APP leaves. A direct root has a
    // supervisor-only identity window and no APP data pages to copy.
    cow: Option<CowRegion>,
    copies: usize,
    promotions: usize,
    /// Private page tables owned by fork children, freed on reap.
    frames: Vec<ChildTables>,
    baseline: u64,
}

impl Scheduler {
    fn pending_copies(&self) -> usize {
        self.cow.as_ref().map_or(0, CowRegion::pending_copies)
    }
}

struct ChildTables {
    pid: Pid,
    root: u64,
    frames: crate::abi::CloneFrames,
}

// A parked family still owns every future COW allocation promised by fork/exec.
// Only the BSP transfers a family between this pool and the active scheduler.
static PARKED_COPIES: AtomicU32 = AtomicU32::new(0);

pub(crate) fn available_frames() -> u64 {
    let free = orbita_mm::available_persistent_frames()
        .saturating_sub(PARKED_COPIES.load(Ordering::Relaxed) as u64);
    // Sparse reservations include dormant families as well as this BSP's
    // active one. These frames must remain available for first writers.
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
    let free = free.saturating_sub(orbita_mm::paging::sparse::pending_writes() as u64);
    free
}

pub(crate) fn park_family() -> Scheduler {
    let family = SCHEDULER.lock().take().expect("active desktop family");
    PARKED_COPIES.fetch_add(family.pending_copies() as u32, Ordering::Relaxed);
    family
}

pub(crate) fn resume_family(family: Scheduler) {
    PARKED_COPIES.fetch_sub(family.pending_copies() as u32, Ordering::Relaxed);
    *SCHEDULER.lock() = Some(family);
}

/// Suspends scheduling for a synchronous nested run.
pub(crate) fn suspend(parent: u32) {
    heap::suspend();
    NESTED_PARENTS.lock().push(parent);
    SUSPEND_DEPTH.fetch_add(1, Ordering::SeqCst);
}

/// Ends a [`suspend`] section.
pub(crate) fn resume() {
    heap::resume();
    NESTED_PARENTS.lock().pop();
    SUSPEND_DEPTH.fetch_sub(1, Ordering::SeqCst);
}

fn suspended() -> bool {
    SUSPEND_DEPTH.load(Ordering::SeqCst) != 0
}

/// Translates the asm-captured frame into the scheduler's portable context.
pub(crate) fn context_from_frame(frame: &ResumeFrame) -> SavedUserContext {
    SavedUserContext {
        rax: frame.rax,
        rbx: frame.rbx,
        rcx: frame.rcx,
        rdx: frame.rdx,
        rsi: frame.rsi,
        rdi: frame.rdi,
        rbp: frame.rbp,
        r8: frame.r8,
        r9: frame.r9,
        r10: frame.r10,
        r11: frame.r11,
        r12: frame.r12,
        r13: frame.r13,
        r14: frame.r14,
        r15: frame.r15,
        rip: frame.rip,
        rsp: frame.rsp,
        rflags: frame.rflags,
    }
}

fn frame_from_slot(slot: &ProcessSlot) -> ResumeFrame {
    let context = &slot.context;
    let mut frame = ResumeFrame::zeroed();
    frame.cr3 = slot.pml4;
    frame.rax = context.rax;
    frame.rbx = context.rbx;
    frame.rcx = context.rcx;
    frame.rdx = context.rdx;
    frame.rsi = context.rsi;
    frame.rdi = context.rdi;
    frame.rbp = context.rbp;
    frame.r8 = context.r8;
    frame.r9 = context.r9;
    frame.r10 = context.r10;
    frame.r11 = context.r11;
    frame.r12 = context.r12;
    frame.r13 = context.r13;
    frame.r14 = context.r14;
    frame.r15 = context.r15;
    frame.rip = context.rip;
    frame.rflags = context.rflags;
    frame.rsp = context.rsp;
    frame.fpu = slot.fpu;
    frame.ymm_hi = slot.ymm_hi;
    frame
}

static DESKTOP_SLICE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Enable desktop preemption even for a single native process.
pub(crate) fn begin_desktop_slice() {
    DESKTOP_SLICE.store(true, Ordering::Relaxed);
    // SAFETY: BSP only. The callback saves a full frame with interrupts masked.
    unsafe { user_timer::set_tick(Some(timer_tick)) };
}

/// End a BSP slice with interrupts masked. Removing the tick separately
/// would mask the LAPIC twice for jobs without a registered user upcall.
pub(crate) fn park_desktop_slice() -> Option<user_timer::Registration> {
    DESKTOP_SLICE.store(false, Ordering::Relaxed);
    user_timer::park()
}

#[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
pub(crate) use heap::{pin_primary, seal_primary};

/// Do not replace a parked, nested or already scheduled foreground family.
#[cfg(any(feature = "test-v2-root", feature = "desktop-source-reader-root"))]
pub(crate) fn foreground_free() -> bool {
    !suspended() && !DESKTOP_SLICE.load(Ordering::Relaxed) && SCHEDULER.lock().is_none()
}

/// A guest stop writes the caller's register buffer without a COW fault.
pub(crate) fn owns_context(root: u64) -> bool {
    !suspended() && SCHEDULER.lock().as_ref().is_some_and(|s|
        s.current == s.leader && s.states.len() == 1 && s.root == root
            && s.pending_copies() == 0)
}

/// True only for a validated, private direct root in the active family.
/// Never infer this from a payload, a command name or a user address.
pub(crate) fn direct_context(root: u64) -> bool {
    !suspended() && SCHEDULER.lock().as_ref().is_some_and(|s|
        s.cow.is_none() && s.root == root && s.current == s.leader && s.states.len() == 1)
}

/// Equivalent to (direct_context || a matching command) && owns_context.
/// The BSP cannot switch a family between these tests while they share
/// the scheduler guard. Never retain this decision across a user entry.
#[cfg(feature = "test-compact-owner")]
pub(crate) fn owns_page_context(root: u64, command_owner: u64) -> bool {
    root != 0 && !suspended() && SCHEDULER.lock().as_ref().is_some_and(|s|
        s.root == root && s.current == s.leader && s.states.len() == 1
            && (s.cow.is_none() || command_owner == root)
            && s.pending_copies() == 0)
}

pub(crate) extern "win64" fn timer_tick() {
    if crate::abi::foreign::tick() {
        return;
    }
    if crate::abi::context::stop(orbita_abi::context::TIMER) {
        if DESKTOP_SLICE.load(Ordering::Relaxed) {
            syscall::finish_ring3(0);
        }
        return;
    }
    if suspended() {
        return;
    }
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return;
    };
    // Fire expired per-process alarms even when the owner is blocked.
    let now_ms = crate::abi::monotonic_ms();
    let mut expired: Vec<Pid> = Vec::new();
    for state in sched.states.iter_mut() {
        if state.alarm_deadline_ms != 0 && now_ms >= state.alarm_deadline_ms {
            state.alarm_deadline_ms = 0;
            expired.push(state.pid);
        }
    }
    let mut tick_finished = false;
    for pid in expired {
        match sched.table.signal_interrupting(pid, SIGALRM, INTERRUPTED_RESULT) {
            SignalAction::Terminate => {
                let current = pid == sched.current;
                terminate(sched, pid, 128 + SIGALRM as i32, SIGALRM);
                if current {
                    if let ExitOutcome::Root(code) = resume_after_exit(sched) {
                        crate::abi::finish_native(code);
                    }
                    tick_finished = true;
                    break;
                }
            }
            _ => {}
        }
    }
    if tick_finished {
        return;
    }
    let frame = syscall::captured_frame();
    // Asynchronous delivery: redirect the interrupted user context to the
    // SDK's signal trampoline on its dedicated stack; PROCESS_SIGNAL_RETURN
    // restores the saved frame after the handlers finish.
    let current = sched.current;
    let deliverable = sched
        .table
        .slot(current)
        .is_some_and(|slot| slot.state == SlotState::Running && slot.job.deliverable());
    if deliverable {
        let can_inject = sched
            .states
            .iter()
            .find(|state| state.pid == current)
            .is_some_and(|state| {
                state.signal_entry != 0
                    && state.signal_stack_top != 0
                    && state.async_frame.is_none()
            });
        if can_inject {
            if let Some(state) = sched.states.iter_mut().find(|state| state.pid == current) {
                state.async_frame = Some(frame);
                let mut modified = frame;
                modified.rip = state.signal_entry;
                modified.rsp = state.signal_stack_top;
                modified.rax = 0;
                modified.rbx = 0;
                modified.rcx = 0;
                modified.rdx = 0;
                modified.rsi = 0;
                modified.rdi = 0;
                modified.rbp = 0;
                modified.r8 = 0;
                modified.r9 = 0;
                modified.r10 = 0;
                modified.r11 = 0;
                modified.r12 = 0;
                modified.r13 = 0;
                modified.r14 = 0;
                modified.r15 = 0;
                syscall::request_switch(&modified);
                return;
            }
        }
    }
    if let Some(next) = sched.table.preempt(
        current,
        frame.cr3,
        context_from_frame(&frame),
        &frame.fpu,
        &frame.ymm_hi,
    ) {
        switch_to(sched, next);
    }
    if DESKTOP_SLICE.load(Ordering::Relaxed) {
        if !syscall::switch_pending() {
            syscall::request_switch(&frame);
        }
        syscall::finish_ring3(0);
    }
}

/// Whether the current process has a deliverable (unblocked, pending) signal.
pub(crate) fn signal_pending_deliverable() -> bool {
    if suspended() {
        return false;
    }
    let guard = SCHEDULER.lock();
    guard.as_ref().is_some_and(|sched| {
        sched
            .table
            .slot(sched.current)
            .is_some_and(|slot| slot.job.deliverable())
    })
}

/// Register the current process's async signal trampoline and stack top.
pub(crate) fn register_signal_entry(entry: u64, stack_top: u64) -> Result<(), AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let region = orbita_abi::APP_BASE..orbita_abi::APP_END;
    if !region.contains(&entry)
        || !region.contains(&stack_top)
        || stack_top & 15 != 0
        || stack_top < orbita_abi::APP_BASE + 4096
    {
        return Err(AbiStatus::InvalidArgument);
    }
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut().ok_or(AbiStatus::Unsupported)?;
    let state = sched
        .states
        .iter_mut()
        .find(|state| state.pid == sched.current)
        .ok_or(AbiStatus::Unsupported)?;
    state.signal_entry = entry;
    state.signal_stack_top = stack_top;
    Ok(())
}

/// Restore the user frame saved while an async signal trampoline was active.
pub(crate) fn signal_return() -> Result<(), AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut().ok_or(AbiStatus::Unsupported)?;
    let state = sched
        .states
        .iter_mut()
        .find(|state| state.pid == sched.current)
        .ok_or(AbiStatus::Unsupported)?;
    let frame = state.async_frame.take().ok_or(AbiStatus::InvalidArgument)?;
    syscall::request_switch(&frame);
    Ok(())
}

/// Arm or disarm the current process's alarm deadline and return the old one.
pub(crate) fn set_alarm(deadline_ms: u64) -> Result<u64, AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut().ok_or(AbiStatus::Unsupported)?;
    let state = sched
        .states
        .iter_mut()
        .find(|state| state.pid == sched.current)
        .ok_or(AbiStatus::Unsupported)?;
    let previous = state.alarm_deadline_ms;
    state.alarm_deadline_ms = deadline_ms;
    Ok(previous)
}

fn free_frame(frame: u64) {
    let released = orbita_mm::free_persistent_frame(orbita_mm::PageFrame {
        start: orbita_mm::PhysAddr(frame),
    });
    if !released {
        static REPORTED: AtomicU32 = AtomicU32::new(0);
        if REPORTED.fetch_add(1, Ordering::Relaxed) < 3 {
            orbita_platform::log_line_fmt(format_args!("paging: rejected unowned frame {frame:#x}"));
        }
    }
}

/// Recover protection faults on user pages, including kernel copyout.
pub(crate) extern "win64" fn page_fault(address: u64, error: u64) -> bool {
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
    if error == 7 && (orbita_mm::paging::sparse::BASE..orbita_mm::paging::sparse::END).contains(&address) {
        let root = orbita_arch_x86_64::cpu::read_cr3();
        return crate::abi::foreign::private_fault_owner(root)
            && heap::private_fault(root, address, error).is_some();
    }
    if !(orbita_abi::APP_BASE..orbita_abi::APP_END).contains(&address) {
        return false;
    }
    let Some(mut guard) = SCHEDULER.try_lock() else {
        return false;
    };
    let Some(sched) = guard.as_mut() else {
        return false;
    };
    let cr3 = orbita_arch_x86_64::cpu::read_cr3();
    if sched.table.slot(sched.current).map(|slot| slot.pml4) != Some(cr3) {
        return false;
    }
    let Some(cow) = sched.cow.as_mut() else { return false; };
    let result = cow.resolve(
        &mut crate::abi::CloneFrames::new(),
        cr3,
        address,
        error,
        |va| {
            let frame = orbita_mm::allocate_persistent_frame()?.start.0;
            // SAFETY: the old user translation is still readable. The new frame
            // is identity mapped outside the reserved APP interval.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    va as *const u8,
                    frame as *mut u8,
                    orbita_mm::PAGE_SIZE,
                );
            }
            Some(frame)
        },
    );
    match result {
        Some(Resolution::Copied) => sched.copies += 1,
        Some(Resolution::Promoted) => sched.promotions += 1,
        None => return false,
    }
    // SAFETY: BSP only, IF masked, this CR3 is still installed.
    unsafe { core::arch::asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags)) };
    true
}

fn release_child(cow: &mut CowRegion, mut child: ChildTables) {
    cow.release(&mut child.frames, child.root, free_frame);
    child.frames.release();
}

/// Discard a validated exec image without copying its old contents on write.
pub(crate) fn reset_image() -> Result<(), AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut().ok_or(AbiStatus::Unsupported)?;
    let cr3 = orbita_arch_x86_64::cpu::read_cr3();
    if sched.table.slot(sched.current).map(|slot| slot.pml4) != Some(cr3) {
        return Err(AbiStatus::IoError);
    }
    let state = sched.states.iter().position(|s| s.pid == sched.current).ok_or(AbiStatus::IoError)?;
    let cow = sched.cow.as_mut().ok_or(AbiStatus::Unsupported)?;
    if !cow.can_replace(available_frames(), sched.states[state].heap.releasable()) {
        return Err(AbiStatus::IoError);
    }
    let zero = orbita_mm::allocate_persistent_frame().ok_or(AbiStatus::IoError)?;
    cow.reset_zeroed(
        &mut crate::abi::CloneFrames::new(),
        cr3,
        zero.start.0,
        free_frame,
    );
    sched.states[state].heap = heap::PrivateHeap::default();
    // SAFETY: only APP leaves changed. No user pointers are live here.
    unsafe { crate::paging_setup::switch_cr3(cr3) };
    Ok(())
}

/// Registers the root process that is about to enter ring 3. `entry`/`user_rsp`
/// are the initial user PC and stack; the root is the only slot that unwinds
/// to the kernel caller on exit.
pub(crate) fn begin_root(pml4: u64, entry: u64, user_rsp: u64, startup: Startup) {
    let cow = CowRegion::new(sdk_layout()).expect("valid SDK layout");
    begin_family(pml4, entry, user_rsp, startup, Some(cow));
}

fn sdk_layout() -> UserSpaceLayout {
    UserSpaceLayout {
        base: crate::paging_setup::APP_REGION_BASE,
        size: crate::paging_setup::APP_REGION_SIZE as u64,
    }
}

/// A direct job owns its checked supervisor-only APP window until all
/// user frames have returned and the kernel address space is restored.
pub(crate) fn begin_direct_root(root: &DirectRoot, entry: u64, user_rsp: u64, startup: Startup) {
    #[cfg(feature = "test-kit")]
    orbita_platform::log_record_fmt(format_args!(
        "desktop: direct root pid={} tables={} supervisor_2m={}",
        startup.pid, DirectRoot::TABLE_COUNT, root.layout().size / orbita_mm::paging::PAGE_SIZE_2M
    ));
    begin_private_root(root, entry, user_rsp, startup);
}

/// The desktop, pinned reader and eligible experimental foreground commands
/// supply a previously validated direct root. Console diagnostics wait until return.
pub(crate) fn begin_private_root(root: &DirectRoot, entry: u64, user_rsp: u64, startup: Startup) {
    // A future caller must not disable COW for a partial reservation.
    assert_eq!(root.layout(), sdk_layout());
    begin_family(root.address(), entry, user_rsp, startup, None);
}

fn begin_family(pml4: u64, entry: u64, user_rsp: u64, startup: Startup, cow: Option<CowRegion>) {
    let pid = Pid(u64::from(startup.pid));
    let mut table = ProcessTable::new(MAX_PROCESSES);
    let context = SavedUserContext::exec_image(entry, user_rsp);
    let kernel_stack_top = syscall::kernel_stack_top();
    if table
        .spawn_at(pid, None, pml4, kernel_stack_top, context)
        .is_none()
    {
        return;
    }
    let _ = table.mark_running(pid);
    let mut sched = Scheduler {
        table,
        current: pid,
        root: pml4,
        leader: pid,
        root_result: None,
        cow,
        copies: 0,
        promotions: 0,
        states: Vec::new(),
        frames: Vec::new(),
        baseline: orbita_mm::persistent_frame_stats().1,
    };
    sched.states.push(ProcessState {
        pid,
        heap: heap::PrivateHeap::default(),
        startup: None,
        files: orbita_fs::ProcessFiles::new(),
        timer: None,
        signal_entry: 0,
        signal_stack_top: 0,
        async_frame: None,
        alarm_deadline_ms: 0,
    });
    crate::abi::install_startup(startup);
    // SAFETY: BSP syscall with IF masked; enables timer preemption and
    // asynchronous signal delivery for this ring-3 root.
    unsafe { user_timer::set_tick(Some(timer_tick)) };
    *SCHEDULER.lock() = Some(sched);
}

/// Ends the root process's scheduler state, freeing every leftover
/// fork address space.
pub(crate) fn end_root() {
    let Some(mut sched) = SCHEDULER.lock().take() else {
        return;
    };
    // SAFETY: BSP syscall with IF masked; the root address space is leaving.
    unsafe { user_timer::set_tick(None) };
    for slot in sched.table.records() {
        crate::abi::release_process_resources(slot.pid.0 as u32);
        crate::abi::children_forget(slot.pid.0 as u32);
    }
    // Detach high tables before releasing any PML4 frames.
    sched.states.clear();
    if let Some(cow) = &mut sched.cow {
        for child in sched.frames.drain(..) {
            release_child(cow, child);
        }
        cow.release(&mut crate::abi::CloneFrames::new(), sched.root, free_frame);
    } else {
        debug_assert!(sched.frames.is_empty());
    }
    if sched.copies != 0 || sched.promotions != 0 {
        // The global counter is comparable only for a synchronous family.
        // Parked desktop families can overlap allocations and free their
        // private APP pages during teardown.
        let restored = if Some(sched.root) != crate::paging_setup::current_user_pml4() {
            "unmeasured"
        } else if orbita_mm::persistent_frame_stats().1 == sched.baseline {
            "true"
        } else {
            "false"
        };
        orbita_platform::log_line_fmt(format_args!(
            "cow: copies={} promotions={} frames_restored={}",
            sched.copies,
            sched.promotions,
            restored
        ));
    }
}

/// Group used for waitpid(0) and synchronous child records.
pub(crate) fn current_group() -> u32 {
    let guard = SCHEDULER.lock();
    guard
        .as_ref()
        .and_then(|s| s.table.slot(s.current))
        .map_or(0, |slot| slot.job.group.0 as u32)
}

/// Nonterminal child events never release the child's address space.
pub(crate) fn take_change(selector: i32, options: u32) -> Option<(u32, u32)> {
    if suspended() {
        return None;
    }
    let mut guard = SCHEDULER.lock();
    let s = guard.as_mut()?;
    s.table
        .take_change(s.current, selector, options)
        .map(|(pid, status)| (pid.0 as u32, status))
}

/// Only a matching live child can make a blocking wait succeed.
pub(crate) fn has_live_child(selector: i32) -> bool {
    if suspended() {
        return false;
    }
    let guard = SCHEDULER.lock();
    let Some(s) = guard.as_ref() else {
        return false;
    };
    let group = s.table.slot(s.current).unwrap().job.group;
    s.table.records().any(|slot| {
        slot.parent == Some(s.current)
            && !matches!(slot.state, SlotState::Exited(_))
            && matches_selector(selector, group, slot.pid, slot.job.group)
    })
}

/// Recheck waiting syscalls after a pipe state transition.
pub(crate) fn pipe_progress() {
    if !suspended() {
        if let Some(s) = SCHEDULER.lock().as_mut() {
            s.table.retry_blocked();
        }
    }
}

/// Synchronous spawn has returned to its parent.
pub(crate) fn notify_child() {
    if !suspended() {
        if let Some(s) = SCHEDULER.lock().as_mut() {
            s.table.slot_mut(s.current).unwrap().job.send(17);
        }
    }
}

/// Releases a reaped child's address space and slot.
pub(crate) fn reap(pid: u32) {
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return;
    };
    release_zombie(sched, Pid(u64::from(pid)));
}

fn release_zombie(sched: &mut Scheduler, pid: Pid) {
    if sched.current == pid || sched.table.reap(pid).is_none() {
        return;
    }
    sched.states.retain(|state| state.pid != pid);
    if let Some(index) = sched.frames.iter().position(|child| child.pid == pid) {
        release_child(sched.cow.as_mut().expect("SDK fork child"), sched.frames.remove(index));
    }
}

/// Recycle kernel-adopted zombies before another fork needs their slots.
/// The old CR3 must have been switched out before its tables can be freed.
fn collect_orphans(sched: &mut Scheduler) {
    if sched.root_result.is_none() {
        return;
    }
    loop {
        let dead = sched
            .table
            .records()
            .find(|slot| {
                slot.pid != sched.current
                    && slot.parent.is_none()
                    && matches!(slot.state, SlotState::Exited(_))
            })
            .map(|slot| slot.pid);
        let Some(pid) = dead else { break };
        release_zombie(sched, pid);
    }
}

/// Blocks the current process in `operation`, saving a context that retries
/// the syscall. Returns true when another process was scheduled (the asm
/// epilogue then switches); false keeps the caller running so it can report
/// `-BUSY`.
pub(crate) fn block_current(operation: u64, request_pointer: u64) -> bool {
    if suspended() {
        return false;
    }
    let frame = syscall::captured_frame();
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return false;
    };
    let pid = sched.current;
    if sched.table.slot(pid).map(|slot| slot.state) != Some(SlotState::Running) {
        return false;
    }
    if sched.table.slot(pid).unwrap().job.deliverable() {
        return false;
    }
    let mut context = context_from_frame(&frame);
    context.restart_syscall(operation, request_pointer, frame.rip);
    sched.table.save_frame(pid, context, &frame.fpu, &frame.ymm_hi);
    let Some(next) = sched.table.block(pid) else {
        // Nothing else is runnable: stay running and let the caller retry.
        let _ = sched.table.mark_running(pid);
        return false;
    };
    switch_to(sched, next);
    true
}

/// Queues `next` as the resume target and updates the scheduler bookkeeping.
fn switch_to(sched: &mut Scheduler, next: Pid) {
    let Some(slot) = sched.table.slot(next) else {
        return;
    };
    let frame = frame_from_slot(slot);
    syscall::request_switch(&frame);
    let _ = sched.table.mark_running(next);
    let incoming = sched.states.iter_mut().find(|s| s.pid == next).unwrap();
    let startup = incoming
        .startup
        .take()
        .expect("ready process without startup");
    let timer = incoming.timer.take();
    let files = core::mem::take(&mut incoming.files);
    let outgoing = sched
        .states
        .iter_mut()
        .find(|s| s.pid == sched.current)
        .unwrap();
    outgoing.startup = crate::abi::exchange_startup(startup);
    outgoing.timer = user_timer::snapshot();
    outgoing.files = core::mem::replace(&mut *crate::abi::READ_DESCRIPTORS.lock(), files);
    user_timer::restore(timer);
    sched.current = next;
}

/// `fork`: clones the caller's live address space and queues the child with
/// the same context and `rax = 0`. The caller keeps running and receives the
/// child pid as the syscall result.
pub(crate) fn fork_current() -> Result<u64, AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let frame = syscall::captured_frame();
    let Some(startup) = crate::abi::current_startup() else {
        return Err(AbiStatus::Unsupported);
    };
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return Err(AbiStatus::Unsupported);
    };
    collect_orphans(sched);
    let cow = sched.cow.as_mut().ok_or(AbiStatus::Unsupported)?;
    let parent = sched.current;
    let Some((source_pml4, state)) = sched.table.slot(parent).map(|slot| (slot.pml4, slot.state))
    else {
        return Err(AbiStatus::IoError);
    };
    if state != SlotState::Running {
        return Err(AbiStatus::IoError);
    }
    if sched.table.len() == sched.table.capacity()
        || source_pml4 != frame.cr3
        || available_frames() < cow.required_capacity(true) as u64
    {
        return Err(AbiStatus::IoError);
    }
    let child = Pid(u64::from(
        orbita_process::startup::allocate_pid().ok_or(AbiStatus::IoError)?,
    ));
    let mut frames = crate::abi::CloneFrames::new();
    let Some(child_pml4) = cow.fork(&mut frames, source_pml4) else {
        frames.release();
        return Err(AbiStatus::IoError);
    };
    // SAFETY: reload the active map to evict writable parent translations.
    unsafe { crate::paging_setup::switch_cr3(source_pml4) };
    let Some(heap) = sched.states.iter().find(|state| state.pid == parent)
        .and_then(|state| state.heap.fork(child_pml4, cow.pending_copies())) else {
        cow.release(&mut frames, child_pml4, free_frame);
        frames.release();
        return Err(AbiStatus::IoError);
    };
    let kernel_stack_top = syscall::kernel_stack_top();
    if sched
        .table
        .spawn_at(
            child,
            Some(parent),
            child_pml4,
            kernel_stack_top,
            context_from_frame(&frame).fork_child(),
        )
        .is_none()
    {
        drop(heap);
        cow.release(&mut frames, child_pml4, free_frame);
        frames.release();
        return Err(AbiStatus::IoError);
    };
    orbita_platform::log_line_fmt(format_args!(
        "cow: fork tables={} shared={}",
        frames.frames.len(),
        crate::paging_setup::APP_REGION_PAGES
    ));
    let mut child_startup = startup;
    child_startup.pid = child.0 as u32;
    crate::abi::pipes_inherit(parent.0 as u32, child.0 as u32);
    let child_slot = sched.table.slot_mut(child).unwrap();
    child_slot.fpu = frame.fpu;
    child_slot.ymm_hi = frame.ymm_hi;
    let (parent_entry, parent_stack) = sched
        .states
        .iter()
        .find(|state| state.pid == parent)
        .map_or((0, 0), |state| (state.signal_entry, state.signal_stack_top));
    sched.states.push(ProcessState {
        pid: child,
        heap,
        startup: Some(child_startup),
        files: crate::abi::READ_DESCRIPTORS.lock().clone(),
        timer: user_timer::snapshot(),
        signal_entry: parent_entry,
        signal_stack_top: parent_stack,
        async_frame: None,
        alarm_deadline_ms: 0,
    });
    // SAFETY: BSP syscall with IF masked. Only user IRQs call timer_tick.
    unsafe { user_timer::set_tick(Some(timer_tick)) };
    sched.frames.push(ChildTables {
        pid: child,
        root: child_pml4,
        frames,
    });
    Ok(child.0)
}

/// Replaces the current process's user context with a fresh image entry
/// (POSIX `execve`): keeps pid, slot and CR3, resets GPRs/rip/rsp, installs
/// the new `Startup` and queues a self-switch so the asm epilogue `iretq`s
/// into the new application entry with fresh x87, MXCSR, XMM and YMM state.
pub(crate) fn exec_current(
    entry: u64,
    user_rsp: u64,
    mut startup: Startup,
) -> Result<(), AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return Err(AbiStatus::Unsupported);
    };
    let pid = sched.current;
    let Some(slot) = sched.table.slot(pid) else {
        return Err(AbiStatus::IoError);
    };
    if slot.state != SlotState::Running {
        return Err(AbiStatus::IoError);
    }
    crate::abi::exec_descriptors(pid.0 as u32);
    sched.table.retry_blocked();
    sched.table.slot_mut(pid).unwrap().job.exec();
    if let Some(state) = sched.states.iter_mut().find(|state| state.pid == pid) {
        state.signal_entry = 0;
        state.signal_stack_top = 0;
        state.async_frame = None;
        state.alarm_deadline_ms = 0;
    }
    startup.pid = pid.0 as u32;
    user_timer::restore(None);
    let context = SavedUserContext {
        rip: entry,
        rsp: user_rsp,
        rflags: 0x202,
        ..SavedUserContext::default()
    };
    let initial = orbita_abi::context::Registers::default();
    sched.table.save_frame(pid, context, &initial.fpu, &initial.ymm_hi);
    let Some(slot) = sched.table.slot(pid) else {
        return Err(AbiStatus::IoError);
    };
    let frame = frame_from_slot(slot);
    syscall::request_switch(&frame);
    crate::abi::install_startup(startup);
    Ok(())
}

/// Record one exit. The launch root adopts descendants, including zombies.
/// After the root exits the kernel owns the remaining family until it drains.
fn terminate(s: &mut Scheduler, pid: Pid, code: i32, signal: u32) {
    let slot = s.table.slot(pid).unwrap();
    let parent = slot.parent;
    let group = slot.job.group.0 as u32;
    if pid == s.leader {
        s.root_result = Some(code);
    }
    let adopter = s.root_result.is_none().then_some(s.leader);
    s.table.exit(pid, code);
    s.table.reparent(pid, adopter);
    crate::abi::reparent_records(pid.0 as u32, adopter.map(|id| id.0 as u32));
    crate::abi::release_process_resources(pid.0 as u32);
    if let Some(parent) = parent {
        let status = if signal == 0 {
            (code as u32 & 255) << 8
        } else {
            signal
        };
        crate::abi::record_child(pid.0 as u32, parent.0 as u32, group, status);
        s.table.slot_mut(parent).unwrap().job.send(17);
    }
    s.table.retry_blocked();
}

fn resume_after_exit(s: &mut Scheduler) -> ExitOutcome {
    // If the last runnable process exited, no external shell can resume
    // the remaining stopped family. Have the kernel issue SIGCONT to one.
    let next = s.table.next_ready().or_else(|| {
        let stranded = s
            .table
            .records()
            .find(|slot| slot.state == SlotState::Stopped)?
            .pid;
        s.table.signal(stranded, SIGCONT);
        Some(stranded)
    });
    if let Some(next) = next {
        switch_to(s, next);
        ExitOutcome::Switched
    } else {
        ExitOutcome::Root(s.root_result.expect("last process without root status"))
    }
}

/// Exit with a normal code or a terminating signal.
pub(crate) fn exit_current(code: i32, signal: u32) -> ExitOutcome {
    if suspended() {
        return ExitOutcome::Root(code);
    }
    let mut guard = SCHEDULER.lock();
    let Some(s) = guard.as_mut() else {
        return ExitOutcome::Root(code);
    };
    terminate(s, s.current, code, signal);
    resume_after_exit(s)
}

fn group_status(error: GroupError) -> AbiStatus {
    match error {
        GroupError::Missing => AbiStatus::NotFound,
        GroupError::Forbidden => AbiStatus::PermissionDenied,
        GroupError::Executed => AbiStatus::Busy,
    }
}

/// Handle the ring-3 job-control operations. All lookups are family-local.
pub(crate) fn control(nr: u64, a: u64, b: u64, c: u64, flags: u64) -> Result<u64, AbiStatus> {
    if suspended() {
        // Nested spawn borrows the caller's CR3 and inherits its group/session.
        // Never let a nested request mutate the suspended parent's slot.
        if nr == op::PROCESS_PPID {
            return Ok(NESTED_PARENTS.lock().last().copied().unwrap_or(0) as u64);
        }
        if !matches!(nr, op::PROCESS_PGID | op::PROCESS_SID)
            || (a != 0 && a != u64::from(crate::abi::live_pid()))
        {
            return Err(AbiStatus::Unsupported);
        }
    }
    let mut guard = SCHEDULER.lock();
    let s = guard.as_mut().ok_or(AbiStatus::Unsupported)?;
    let me = s.current;
    let target = if a == 0 || suspended() { me } else { Pid(a) };
    let slot = s.table.slot(me).ok_or(AbiStatus::NotFound)?;
    let group = slot.job.group;
    let session = slot.job.session;
    match nr {
        op::PROCESS_PPID => Ok(slot.parent.map_or(0, |pid| pid.0)),
        op::PROCESS_PGID | op::PROCESS_SID => {
            let job = s.table.slot(target).ok_or(AbiStatus::NotFound)?.job;
            Ok(if nr == op::PROCESS_PGID {
                job.group.0
            } else {
                job.session.0
            })
        }
        op::PROCESS_SETSID => s.table.setsid(me).map(|id| id.0).map_err(group_status),
        op::PROCESS_SETPGID => {
            if a > i32::MAX as u64 || b > i32::MAX as u64 {
                return Err(AbiStatus::InvalidArgument);
            }
            let new = if b == 0 { target } else { Pid(b) };
            s.table.setpgid(me, target, new).map_err(group_status)?;
            Ok(0)
        }
        op::PROCESS_PENDING => Ok(s.table.slot_mut(me).unwrap().job.take_pending() as u64),
        op::PROCESS_MASK => {
            let (blocked, ignored) = slot.job.masks();
            Ok(u64::from(if a == 0 { blocked } else { ignored }))
        }
        op::PROCESS_POLICY => {
            let job = &mut s.table.slot_mut(me).unwrap().job;
            job.policy(a as u32, b as u32, c as u32);
            job.suppress_stop_notice(flags == 1);
            Ok(0)
        }
        op::PROCESS_KILL => {
            if !matches!(b, 0..=15 | 17..=19 | 28) || a != (a as i32 as i64 as u64) {
                return Err(AbiStatus::InvalidArgument);
            }
            let selector = a as i32;
            let sender = crate::abi::current_startup().ok_or(AbiStatus::Unsupported)?;
            let mut matched = false;
            let mut targets = Vec::new();
            let signo = b as u32;
            for state in &s.states {
                let pid = state.pid;
                let slot = s.table.slot(pid).unwrap();
                if matches!(slot.state, SlotState::Exited(_))
                    || (selector == -1 && pid == me)
                    || !matches_selector(selector, group, pid, slot.job.group)
                {
                    continue;
                }
                matched = true;
                let dest = state.startup.as_ref().unwrap_or(&sender);
                if pid != me
                    && !(signo == SIGCONT && slot.job.session == session)
                    && !may_signal(sender.real_uid, sender.uid, dest.real_uid, dest.saved_uid)
                {
                    continue;
                }
                targets.push(pid);
            }
            if !matched {
                return Err(AbiStatus::NotFound);
            }
            if targets.is_empty() {
                return Err(AbiStatus::PermissionDenied);
            }
            if signo == SIGSTOP && !s.table.can_stop(&targets) {
                return Err(AbiStatus::Busy);
            }
            let mut self_exit = false;
            for pid in targets {
                if s.table.signal_interrupting(pid, signo, INTERRUPTED_RESULT)
                    == SignalAction::Terminate
                {
                    self_exit |= pid == me;
                    terminate(s, pid, 128 + signo as i32, signo);
                }
            }
            if self_exit {
                if let ExitOutcome::Root(code) = resume_after_exit(s) {
                    crate::abi::finish_native(code);
                }
            } else if s.table.slot(me).unwrap().state == SlotState::Stopped {
                // Resume after kill/raise, not at the syscall like a blocked read.
                let frame = syscall::captured_frame();
                let mut context = context_from_frame(&frame);
                context.rax = 0;
                s.table.save_frame(me, context, &frame.fpu, &frame.ymm_hi);
                s.table.retry_blocked();
                let next = s
                    .table
                    .next_ready()
                    .expect("validated stop has a runnable peer");
                switch_to(s, next);
            }
            Ok(0)
        }
        _ => Err(AbiStatus::InvalidArgument),
    }
}

/// A window may suspend the family only if no other process needs the CPU.
/// Keep an expired alarm runnable until the next user tick delivers it.
pub(crate) fn park_alarm(now: u64) -> Option<u64> {
    if suspended() {
        return None;
    }
    let guard = SCHEDULER.lock();
    let sched = guard.as_ref().filter(|s| s.table.live_count() == 1)?;
    let alarm = sched.states.iter().find(|s| s.pid == sched.current)?.alarm_deadline_ms;
    (alarm == 0 || alarm > now).then_some(alarm)
}
