//! BSP ring-3 process scheduler.
//!
//! The shared kernel stack is safe because switching happens only after
//! syscall dispatch or at a timer interrupt from user mode. A blocked
//! syscall is rewound for retry. Timer frames resume at the exact user PC.
//!
//! Address spaces are private: `fork` clones the live USER PML4 and every app
//! page into persistent frames, and reaping the child frees them again.
//! A nested synchronous `spawn` (which runs inside a live parent syscall)
//! suspends the scheduler so its emulated child never touches the table.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use spin::Mutex;

use orbita_abi::AbiStatus;
use orbita_arch_x86_64::syscall::{self, ResumeFrame};
use orbita_arch_x86_64::user_timer;
use orbita_process::startup::Startup;
use orbita_process::{Pid, ProcessTable, SavedUserContext, SlotState};

const MAX_PROCESSES: usize = 16;

static SCHEDULER: Mutex<Option<Scheduler>> = Mutex::new(None);
/// >0 while a synchronous nested run owns the machine (no switching).
static SUSPEND_DEPTH: AtomicU32 = AtomicU32::new(0);

/// Result of terminating the current process.
pub(crate) enum ExitOutcome {
    /// The scheduler does not own this process; unwind to the kernel caller.
    Root,
    /// Another process was scheduled; the asm epilogue resumes it.
    Switched,
}

struct ProcessState {
    pid: Pid,
    // The running process owns the live ABI startup instead.
    startup: Option<Startup>,
    timer: Option<user_timer::Registration>,
}

struct Scheduler {
    table: ProcessTable,
    current: Pid,
    states: Vec<ProcessState>,
    /// Cloned address-space frames owned by fork children, freed on reap.
    frames: Vec<(Pid, Vec<u64>)>,
}

/// Suspends scheduling for a synchronous nested run.
pub(crate) fn suspend() {
    SUSPEND_DEPTH.fetch_add(1, Ordering::SeqCst);
}

/// Ends a [`suspend`] section.
pub(crate) fn resume() {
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

fn frame_from_slot(cr3: u64, context: &SavedUserContext, fpu: &[u8; 512]) -> ResumeFrame {
    let mut frame = ResumeFrame::zeroed();
    frame.cr3 = cr3;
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
    frame.fpu = *fpu;
    frame
}

extern "win64" fn timer_tick() {
    if suspended() {
        return;
    }
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return;
    };
    let frame = syscall::captured_frame();
    if let Some(next) = sched.table.preempt(
        sched.current,
        frame.cr3,
        context_from_frame(&frame),
        frame.fpu,
    ) {
        switch_to(sched, next);
    }
}

fn free_frames(frames: &[u64]) {
    for frame in frames {
        orbita_mm::free_persistent_frame(orbita_mm::PageFrame {
            start: orbita_mm::PhysAddr(*frame),
        });
    }
}

/// Registers the root process that is about to enter ring 3. `entry`/`user_rsp`
/// are the initial user PC and stack; the root is the only slot that unwinds
/// to the kernel caller on exit.
pub(crate) fn begin_root(pml4: u64, entry: u64, user_rsp: u64, startup: Startup) {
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
        states: Vec::new(),
        frames: Vec::new(),
    };
    sched.states.push(ProcessState {
        pid,
        startup: None,
        timer: None,
    });
    crate::abi::install_startup(startup);
    *SCHEDULER.lock() = Some(sched);
}

/// Ends the root process's scheduler state, freeing every leftover
/// fork address space.
pub(crate) fn end_root() {
    let Some(mut sched) = SCHEDULER.lock().take() else {
        return;
    };
    for (_, frames) in sched.frames.drain(..) {
        free_frames(&frames);
    }
}

/// True when the current root owns a child that has not exited yet.
pub(crate) fn has_live_child() -> bool {
    if suspended() {
        return false;
    }
    let guard = SCHEDULER.lock();
    guard
        .as_ref()
        .is_some_and(|sched| sched.table.has_live_child(sched.current))
}

/// Releases a reaped child's address space and slot.
pub(crate) fn reap(pid: u32) {
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return;
    };
    let pid = Pid(u64::from(pid));
    if let Some(index) = sched.frames.iter().position(|(owner, _)| *owner == pid) {
        let (_, frames) = sched.frames.remove(index);
        free_frames(&frames);
    }
    sched.states.retain(|state| state.pid != pid);
    if sched.current != pid {
        let _ = sched.table.reap(pid);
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
    let mut context = context_from_frame(&frame);
    context.restart_syscall(operation, request_pointer, frame.rip);
    sched.table.save_frame(pid, context, frame.fpu);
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
    let frame = frame_from_slot(slot.pml4, &slot.context, &slot.fpu);
    syscall::request_switch(&frame);
    let _ = sched.table.mark_running(next);
    let incoming = sched.states.iter_mut().find(|s| s.pid == next).unwrap();
    let startup = incoming.startup.take().expect("ready process without startup");
    let timer = incoming.timer.take();
    let outgoing = sched.states.iter_mut().find(|s| s.pid == sched.current).unwrap();
    outgoing.startup = crate::abi::exchange_startup(startup);
    outgoing.timer = user_timer::snapshot();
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
    let parent = sched.current;
    let Some((source_pml4, state)) = sched
        .table
        .slot(parent)
        .map(|slot| (slot.pml4, slot.state))
    else {
        return Err(AbiStatus::IoError);
    };
    if state != SlotState::Running {
        return Err(AbiStatus::IoError);
    }
    let layout = orbita_mm::paging::UserSpaceLayout {
        base: crate::paging_setup::APP_REGION_BASE,
        size: crate::paging_setup::APP_REGION_SIZE as u64,
    };
    let mut frames = crate::abi::CloneFrames::new();
    crate::paging_setup::restore_kernel_address_space();
    let cloned = orbita_mm::paging::clone_user_address_space(
        &mut frames,
        source_pml4,
        layout,
        &crate::abi::IdentityAppMemory,
    );
    // SAFETY: `source_pml4` is the caller's live user map; every kernel
    // address stays translated by it (it is a clone of the kernel chain).
    unsafe { crate::paging_setup::switch_cr3(source_pml4) };
    let Some(child_pml4) = cloned else {
        frames.release();
        return Err(AbiStatus::IoError);
    };
    let kernel_stack_top = syscall::kernel_stack_top();
    let Some(child) = sched.table.fork_with_context(
        parent,
        child_pml4,
        kernel_stack_top,
        context_from_frame(&frame),
    ) else {
        frames.release();
        return Err(AbiStatus::IoError);
    };
    let mut child_startup = startup;
    child_startup.pid = child.0 as u32;
    sched.table.slot_mut(child).unwrap().fpu = frame.fpu;
    sched.states.push(ProcessState {
        pid: child,
        startup: Some(child_startup),
        timer: user_timer::snapshot(),
    });
    // SAFETY: BSP syscall with IF masked. Only user IRQs call timer_tick.
    unsafe { user_timer::set_tick(Some(timer_tick)) };
    sched.frames.push((child, frames.frames));
    Ok(child.0)
}

/// Replaces the current process's user context with a fresh image entry
/// (POSIX `execve`): keeps pid, slot and CR3, resets GPRs/rip/rsp, installs
/// the new `Startup` and queues a self-switch so the asm epilogue `iretq`s
/// into the new ELF entry. The captured FXSAVE image is kept (valid MXCSR).
pub(crate) fn exec_current(entry: u64, user_rsp: u64, mut startup: Startup) -> Result<(), AbiStatus> {
    if suspended() {
        return Err(AbiStatus::Unsupported);
    }
    let captured = syscall::captured_frame();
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
    startup.pid = pid.0 as u32;
    user_timer::restore(None);
    let context = SavedUserContext {
        rip: entry,
        rsp: user_rsp,
        rflags: 0x202,
        ..SavedUserContext::default()
    };
    sched.table.save_frame(pid, context, captured.fpu);
    let Some(slot) = sched.table.slot(pid) else {
        return Err(AbiStatus::IoError);
    };
    let frame = frame_from_slot(slot.pml4, &slot.context, &slot.fpu);
    syscall::request_switch(&frame);
    crate::abi::install_startup(startup);
    Ok(())
}

/// Terminates the current process. A child records its status for the
/// parent, wakes it, and schedules it; the root keeps the existing
/// `finish_ring3` unwind.
pub(crate) fn exit_current(code: i32) -> ExitOutcome {
    if suspended() {
        return ExitOutcome::Root;
    }
    let mut guard = SCHEDULER.lock();
    let Some(sched) = guard.as_mut() else {
        return ExitOutcome::Root;
    };
    let pid = sched.current;
    let Some(parent) = sched.table.slot(pid).and_then(|slot| slot.parent) else {
        return ExitOutcome::Root;
    };
    let _ = sched.table.exit(pid, code);
    if sched.table.live_count() <= 1 {
        // SAFETY: BSP syscall with IF masked, no peer can run.
        unsafe { user_timer::set_tick(None) };
    }
    crate::abi::record_child(pid.0 as u32, parent.0 as u32, code);
    let _ = sched.table.wake(parent);
    let Some(next) = sched.table.next_ready() else {
        return ExitOutcome::Root;
    };
    switch_to(sched, next);
    ExitOutcome::Switched
}
