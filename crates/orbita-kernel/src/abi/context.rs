//! A user-mode runtime can run a second instruction stream inside its own
//! address space. Only the BSP trampoline may own a return frame. Every stop
//! prevents the user context from calling the Orbita ABI directly.
//! Explicit Linux contexts may complete bounded local calls before a stop.
mod local;
use super::{CloneFrames, RING3_EXEC, mapped_user_buffer};
use core::{
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};
use orbita_abi::{
    SyscallReq,
    context::{LEGACY_SIZE, RETRY, Registers},
};
use orbita_arch_x86_64::{
    msr,
    syscall::{self, ResumeFrame},
};
use spin::Mutex;

const IA32_FS_BASE: u32 = 0xc0000100;

struct Return {
    caller: ResumeFrame,
    output: u64,
    output_len: usize,
    fs_base: u64,
    local: Option<orbita_abi::context::linux::Linux>,
    remaining: u16,
}

static RETURN: Mutex<Option<Return>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(super) fn run(req: SyscallReq) -> u64 {
    let local = orbita_abi::context::linux::Linux::decode(req.a3, req.a4);
    if !RING3_EXEC.load(Ordering::Relaxed)
        // A legacy caller cannot carry upper halves across stops.
        || !(req.a2 == size_of::<Registers>() as u64
            || (req.a2 == LEGACY_SIZE as u64 && !orbita_arch_x86_64::cpu::avx_enabled()))
        || (req.a3 | req.a4 != 0 && local.is_none())
        || !mapped_user_buffer(req.a1, req.a2)
    {
        return 0;
    }
    if !syscall::ring3_active() {
        // The stopped AP request only moves the job to the BSP.
        return RETRY;
    }
    let caller = syscall::captured_frame();
    if !crate::scheduler::owns_context(caller.cr3) || syscall::switch_pending() {
        return 0;
    }
    // SAFETY: private, checked buffer in this root, all bit patterns valid.
    let mut regs = if req.a2 == size_of::<Registers>() as u64 {
        unsafe { ptr::read_unaligned(req.a1 as *const Registers) }
    } else {
        let mut legacy = Registers::default();
        // SAFETY: the checked prefix ends immediately before ymm_hi.
        unsafe {
            ptr::copy_nonoverlapping(
                req.a1 as *const u8, ptr::from_mut(&mut legacy).cast(), LEGACY_SIZE,
            );
        }
        legacy
    };
    let mem = CloneFrames::new();
    if !regs.sanitize()
        || !(orbita_mm::paging::arena::contains(&mem, caller.cr3, regs.rip, 1)
            || orbita_mm::paging::sparse::accessible(&mem, caller.cr3, regs.rip)
            || orbita_mm::paging::fixed::accessible(&mem, caller.cr3, regs.rip))
    {
        return 0;
    }
    let frame = frame_for(caller.cr3, &regs);
    // SAFETY: Ring 0 on the BSP, interrupts off. FS is not a kernel TLS
    // register. Restore the old base at every stop, including a fatal fault.
    let fs_base = unsafe { msr::read(IA32_FS_BASE) };
    *RETURN.lock() = Some(Return {
        caller,
        output: req.a1,
        output_len: req.a2 as usize,
        fs_base,
        local,
        // Force a normal stop periodically for cooperative deadlines even
        // on machines where a timer is not available during this quantum.
        remaining: 256,
    });
    ACTIVE.store(true, Ordering::Relaxed);
    unsafe { msr::write(IA32_FS_BASE, regs.fs_base) };
    // SAFETY: owns_context checked this private, non-COW root. Mapping
    // operations complete their invalidations before returning to ring 3.
    unsafe { syscall::request_context_switch(&frame) };
    0
}

fn take() -> Option<(Return, u64)> {
    if !ACTIVE.load(Ordering::Relaxed) {
        return None;
    }
    let saved = RETURN.lock().take()?;
    ACTIVE.store(false, Ordering::Relaxed);
    // SAFETY: same BSP and pinned root as in run(). Saved MSR came from CPU.
    let fs = unsafe { msr::read(IA32_FS_BASE) };
    unsafe { msr::write(IA32_FS_BASE, saved.fs_base) };
    Some((saved, fs))
}

/// Intercept the stop before the scheduler or syscall table sees guest state.
pub(crate) fn stop(reason: u64) -> bool {
    if reason == orbita_abi::context::SYSCALL && local::reply() {
        return true;
    }
    let Some((mut saved, fs_base)) = take() else {
        return false;
    };
    let frame = syscall::captured_frame();
    let regs = registers(frame, fs_base);
    // SAFETY: the root and mappings have not changed since validation. No
    // Orbita syscall or task switch occurs before returning this snapshot.
    unsafe {
        ptr::copy_nonoverlapping(
            ptr::from_ref(&regs).cast::<u8>(), saved.output as *mut u8, saved.output_len,
        );
    }
    saved.caller.rax = reason;
    // SAFETY: the intercepted context has not entered the system call
    // dispatcher or changed mappings. A deferred timer return drops the hint.
    unsafe { syscall::request_context_switch(&saved.caller) };
    true
}

/// Same requirements as enter_ring3. A CPU fault can bypass both stop paths.
pub(super) unsafe fn enter(entry: u64, stack: u64) -> u64 {
    let code = unsafe { syscall::enter_ring3(entry, stack) };
    let _ = take();
    code
}

/// Assemble a sanitized user frame with a root selected by the kernel.
pub(super) fn frame_for(root: u64, regs: &Registers) -> ResumeFrame {
    ResumeFrame {
        cr3: root,
        rax: regs.rax,
        rbx: regs.rbx,
        rcx: regs.rcx,
        rdx: regs.rdx,
        rsi: regs.rsi,
        rdi: regs.rdi,
        rbp: regs.rbp,
        r8: regs.r8,
        r9: regs.r9,
        r10: regs.r10,
        r11: regs.r11,
        r12: regs.r12,
        r13: regs.r13,
        r14: regs.r14,
        r15: regs.r15,
        rip: regs.rip,
        rflags: regs.rflags,
        rsp: regs.rsp,
        fpu: regs.fpu,
        ymm_hi: regs.ymm_hi,
        code32: 0,
    }
}

/// Collect the stopped context without disclosing the kernel-selected CR3.
pub(super) fn registers(frame: ResumeFrame, fs_base: u64) -> Registers {
    Registers {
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
        rflags: frame.rflags,
        rsp: frame.rsp,
        fs_base,
        reserved: 0,
        fpu: frame.fpu,
        ymm_hi: frame.ymm_hi,
    }
}
