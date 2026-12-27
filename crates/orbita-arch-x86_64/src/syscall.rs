//! `syscall`/`sysret` gate (stage A, roadmap A.5).
//!
//! BSP syscall dispatcher. APs use a separate gate in [`crate::ap_user`].
//!
//! * user → kernel: `rax` = syscall number, args in `rdi`, `rsi`, `rdx`
//!   (SysV side of the SDK); `rcx`/`r11` carry the return
//!   `rip`/`rflags` (hardware convention).
//! * kernel → user: result in `rax`. The syscall instruction is not a
//!   Win64 function call: preserve the application's SSE registers across
//!   the dispatcher. The current x86-64 target uses SSE2, not AVX.
//! * STAR: kernel CS `0x08`, user base `0x1B` → SYSRET loads
//!   `CS=0x2B`, `SS=0x23` (matches [`crate::gdt`]).
//! * FMASK clears IF for the whole kernel side of the gate.
//!
//! The gate uses a dedicated kernel stack. Interrupts arriving in ring 3
//! use the separate TSS.rsp0 stack installed by `gdt`.
//! Ring-3 termination: the dispatcher calls [`finish_ring3`] on the EXIT
//! syscall; the asm epilogue then unwinds to the kernel context saved by
//! [`enter_ring3`] instead of executing `sysret` (the exit code travels
//! back in `rax`).

use core::arch::global_asm;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use crate::msr;

/// MSR addresses for the syscall gate.
const MSR_STAR: u32 = 0xC000_0081;
const MSR_LSTAR: u32 = 0xC000_0082;
const MSR_CSTAR: u32 = 0xC000_0083;
const MSR_FMASK: u32 = 0xC000_0084;
const MSR_EFER: u32 = 0xC000_0080;
/// EFER bit 0: SYSCALL/SYSRET enable.
const EFER_SCE: u64 = 1;
/// Flags cleared on syscall entry: IF + the always-1 bit.
const SYSCALL_FLAG_MASK: u64 = 0x202;

/// Socket syscalls can drive the NIC, protocol stack and local services
/// synchronously. Reserve the same aligned budget at every nesting level.
pub const KERNEL_STACK_BYTES: usize = 64 * 1024;

/// Validate registers read by the boot stub *after* SYSRET. A bad SS can
/// remain unnoticed until an IRQ tries to IRET back to the application.
pub fn roundtrip_status(ss: u64, cs: u64, echo: u64) -> u64 {
    u64::from(ss as u16 != crate::gdt::USER_DATA_SELECTOR)
        | (u64::from(cs as u16 != crate::gdt::USER_CODE64_SELECTOR) << 1)
        | (u64::from(echo != 0x5a3c_c35b) << 2)
}

/// Complete ring-3 state used by the cooperative process scheduler.
///
/// The layout is the ABI between `orbita_resume_frame` (assembly) and Rust:
/// `cr3` is loaded first, `fpu` (FXSAVE area, 16-byte aligned) is restored
/// with `fxrstor64`, the 15 GPRs plus `rip`/`rflags`/`rsp` are loaded last,
/// then `iretq` returns to ring 3. `resume_frame_offsets_are_stable` pins the
/// offsets the assembly uses.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct ResumeFrame {
    pub cr3: u64,
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rflags: u64,
    pub rsp: u64,
    /// Set only by the kernel for an IA-32 IRET, never a user selector.
    pub code32: u64,
    /// FXSAVE64 image captured at syscall entry (16-byte aligned by repr).
    pub fpu: [u8; 512],
}

impl ResumeFrame {
    pub const fn zeroed() -> Self {
        Self {
            cr3: 0,
            rax: 0,
            rbx: 0,
            rcx: 0,
            rdx: 0,
            rsi: 0,
            rdi: 0,
            rbp: 0,
            r8: 0,
            r9: 0,
            r10: 0,
            r11: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rip: 0,
            rflags: 0,
            rsp: 0,
            code32: 0,
            fpu: [0; 512],
        }
    }
}

/// Offset of the FXSAVE area inside [`ResumeFrame`].
pub const RESUME_FRAME_FPU_OFFSET: usize = 160;

/// Test syscall: echoes `a1 + 1` back to ring 3.
pub const SYSCALL_ECHO: u64 = 0x1000;
/// Test syscall: finishes the ring-3 self-test, resumes the kernel.
pub const SYSCALL_DONE: u64 = 0x1001;

global_asm!(
    r#"
    .section .bss
    .align 16
orbita_syscall_kernel_stack:
    .zero {stack_bytes}
orbita_syscall_kernel_stack_end:
    .align 8
    .global orbita_syscall_user_rsp
orbita_syscall_user_rsp:
    .zero 8
    .align 8
    .global orbita_ring3_finished
orbita_ring3_finished:
    .zero 8
    .align 8
    .global orbita_syscall_ring0
orbita_syscall_ring0:
    .zero 1
    .align 16
    # Four 256-byte saved ring-3 resume contexts (nested executions).
orbita_ring3_context_slots:
    .zero 1024
orbita_ring3_context_slots_end:
    .section .data
    .align 8
orbita_ring3_context:
    .quad orbita_ring3_context_slots
    .align 8
    # Top of the kernel stack used by syscall entry; nested runs install a
    # private child stack and restore this value afterwards.
    .global orbita_syscall_kernel_stack_ptr
orbita_syscall_kernel_stack_ptr:
    .quad orbita_syscall_kernel_stack_end
    # Complete user frame captured at every syscall entry (ResumeFrame:
    # 672 bytes, fpu area at offset 160 is 16-byte aligned).
    .section .bss
    .align 16
    .global orbita_syscall_frame
orbita_syscall_frame:
    .zero 672
    # Frame the process scheduler wants to resume after the dispatcher
    # returns; zero means "return to the current process".
    .align 16
    .global orbita_switch_frame
orbita_switch_frame:
    .zero 672
    .align 8
    .global orbita_switch_target
orbita_switch_target:
    .zero 8
    .section .text

    # Kill path for user-mode CPU faults (roadmap A.7): the fault handler
    # detects CS.RPL=3 with a ring-3 execution active and tail-calls here
    # instead of halting. Same context restore as the EXIT unwind, with
    # the fault sentinel as the returned exit code. The full Win64
    # callee-saved set is restored explicitly: the unwind skips the fault
    # handler's own epilogue, so its working registers must not leak.
    .global orbita_x86_64_ring3_kill_restore
orbita_x86_64_ring3_kill_restore:
    mov qword ptr [rip + orbita_ring3_finished], 0
    sub qword ptr [rip + orbita_ring3_context], 256
    mov r10, [rip + orbita_ring3_context]
    mov rdi, [r10 + 8]
    mov rsi, [r10 + 16]
    mov rbx, [r10 + 24]
    mov rbp, [r10 + 32]
    mov r12, [r10 + 40]
    mov r13, [r10 + 48]
    mov r14, [r10 + 56]
    mov r15, [r10 + 64]
    movaps xmm6, [r10 + 80]
    movaps xmm7, [r10 + 96]
    movaps xmm8, [r10 + 112]
    movaps xmm9, [r10 + 128]
    movaps xmm10, [r10 + 144]
    movaps xmm11, [r10 + 160]
    movaps xmm12, [r10 + 176]
    movaps xmm13, [r10 + 192]
    movaps xmm14, [r10 + 208]
    movaps xmm15, [r10 + 224]
    mov rsp, [r10 + 0]
    mov rax, 0xCAFEF139
    ret

    .macro capture_user_registers
    mov [rip + orbita_syscall_frame + 8], rax
    mov [rip + orbita_syscall_frame + 16], rbx
    mov [rip + orbita_syscall_frame + 24], rcx
    mov [rip + orbita_syscall_frame + 32], rdx
    mov [rip + orbita_syscall_frame + 40], rsi
    mov [rip + orbita_syscall_frame + 48], rdi
    mov [rip + orbita_syscall_frame + 56], rbp
    mov [rip + orbita_syscall_frame + 64], r8
    mov [rip + orbita_syscall_frame + 72], r9
    mov [rip + orbita_syscall_frame + 80], r10
    mov [rip + orbita_syscall_frame + 88], r11
    mov [rip + orbita_syscall_frame + 96], r12
    mov [rip + orbita_syscall_frame + 104], r13
    mov [rip + orbita_syscall_frame + 112], r14
    mov [rip + orbita_syscall_frame + 120], r15
    mov r10, cr3
    mov [rip + orbita_syscall_frame], r10
    fxsave64 [rip + orbita_syscall_frame + 160]
    cld  # The user context may use backward string operations.
    .endm

    .global orbita_timer_preempt
orbita_timer_preempt:
    # Only CPL3 reaches here. Hardware pushed RIP, CS, flags, RSP, SS
    # on the aligned TSS stack. RCX and R11 are ordinary user registers.
    capture_user_registers
    xor r10d, r10d
    cmp word ptr [rsp + 8], 0x1B
    sete r10b
    mov [rip + orbita_syscall_frame + 152], r10
    mov r10, [rsp]
    mov [rip + orbita_syscall_frame + 128], r10
    mov r10, [rsp + 16]
    mov [rip + orbita_syscall_frame + 136], r10
    mov r10, [rsp + 24]
    mov [rip + orbita_syscall_frame + 144], r10
    sub rsp, 40         # Win64 shadow space + alignment
    call qword ptr [rip + {tick}]
    # A desktop slice ended. Keep the queued user frame for the next entry.
    cmp qword ptr [rip + orbita_ring3_finished], 0
    jne orbita_syscall_done_path
    cmp qword ptr [rip + orbita_switch_target], 0
    jne orbita_resume_frame
    lea r10, [rip + orbita_syscall_frame]
    jmp orbita_restore_user

    .global orbita_x86_64_syscall_entry
orbita_x86_64_syscall_entry:
    capture_user_registers
    mov qword ptr [rip + orbita_syscall_frame + 152], 0
    mov [rip + orbita_syscall_frame + 128], rcx
    mov [rip + orbita_syscall_frame + 136], r11
    mov r10, rsp
    mov [rip + orbita_syscall_frame + 144], r10
    mov [rip + orbita_syscall_user_rsp], rsp
    mov rsp, [rip + orbita_syscall_kernel_stack_ptr]
    push rcx
    push r11
    mov rcx, rax        # nr    -> Win64 arg1
    mov r9,  rdx        # arg3  -> Win64 arg4 (set first: rdx is next)
    mov rdx, rdi        # arg1  -> Win64 arg2
    mov r8,  rsi        # arg2  -> Win64 arg3
    # SYSCALL is not a function call on the user side. Win64 preserves
    # XMM6-15; preserve XMM0-5 across dispatch before either return path.
    # Two pushes kept the stack aligned. The first 32 B are shadow space;
    # the six slots above it stay private to this assembly frame.
    sub rsp, 128
    movaps [rsp + 32], xmm0
    movaps [rsp + 48], xmm1
    movaps [rsp + 64], xmm2
    movaps [rsp + 80], xmm3
    movaps [rsp + 96], xmm4
    movaps [rsp + 112], xmm5
    call orbita_x86_64_syscall_dispatch
    movaps xmm0, [rsp + 32]
    movaps xmm1, [rsp + 48]
    movaps xmm2, [rsp + 64]
    movaps xmm3, [rsp + 80]
    movaps xmm4, [rsp + 96]
    movaps xmm5, [rsp + 112]
    add rsp, 128
    cmp byte ptr [rip + orbita_syscall_ring0], 0
    jne orbita_syscall_ring0_return
    cmp qword ptr [rip + orbita_switch_target], 0
    jne orbita_resume_frame
    cmp qword ptr [rip + orbita_ring3_finished], 0
    jne orbita_syscall_done_path
    pop r11
    pop rcx
    mov rsp, [rip + orbita_syscall_user_rsp]
    sysretq
orbita_syscall_ring0_return:
    # Ring-0 caller (pre-switch autoruns): SYSRET always lands in ring 3,
    # so resume via flags restore + jump instead. No privilege machinery
    # is involved (same CPL), the saved RSP carries the caller's stack.
    pop r11             # rflags
    pop rcx             # rip
    mov rsp, [rip + orbita_syscall_user_rsp]
    push r11
    popfq
    jmp rcx
orbita_resume_frame:
    # Process switches always reload CR3. Only a synchronous user context
    # within the same root may retain translations. Clear its tag BEFORE
    # accessing the aligned frame, then verify the actual installed root.
    mov r10, [rip + orbita_switch_target]
    mov qword ptr [rip + orbita_switch_target], 0
    btr r10, 0
    jnc orbita_load_user_root
    mov rax, cr3
    cmp rax, [r10 + 0]
    je orbita_restore_user
orbita_load_user_root:
    mov rax, [r10 + 0]
    mov cr3, rax
    .global orbita_restore_user
orbita_restore_user:
    fxrstor64 [r10 + 160]
    # iretq frame: SS, RSP, RFLAGS, CS, RIP.
    push 0x23
    push qword ptr [r10 + 144]
    push qword ptr [r10 + 136]
    cmp qword ptr [r10 + 152], 1
    jne 8f
    mov ax, 0x23
    mov ds, ax
    mov es, ax
    push 0x1B
    jmp 9f
8:
    push 0x2B
9:
    push qword ptr [r10 + 128]
    mov rax, [r10 + 8]
    mov rbx, [r10 + 16]
    mov rcx, [r10 + 24]
    mov rdx, [r10 + 32]
    mov rsi, [r10 + 40]
    mov rdi, [r10 + 48]
    mov rbp, [r10 + 56]
    mov r8,  [r10 + 64]
    mov r9,  [r10 + 72]
    mov r11, [r10 + 88]
    mov r12, [r10 + 96]
    mov r13, [r10 + 104]
    mov r14, [r10 + 112]
    mov r15, [r10 + 120]
    mov r10, [r10 + 80]
    iretq

orbita_syscall_done_path:
    # Ring-3 execution finished (EXIT syscall / self-test DONE): resume
    # the kernel context that entered ring 3. RDI/RSI and XMM6-15 are
    # Win64-callee-saved but SysV-volatile (the application clobbers
    # them); the GPR callee-saved set is restored explicitly too —
    # symmetric with the kill path and robust against any handler
    # codegen (rax = exit code).
    mov qword ptr [rip + orbita_ring3_finished], 0
    sub qword ptr [rip + orbita_ring3_context], 256
    mov r10, [rip + orbita_ring3_context]
    mov rdi, [r10 + 8]
    mov rsi, [r10 + 16]
    mov rbx, [r10 + 24]
    mov rbp, [r10 + 32]
    mov r12, [r10 + 40]
    mov r13, [r10 + 48]
    mov r14, [r10 + 56]
    mov r15, [r10 + 64]
    movaps xmm6, [r10 + 80]
    movaps xmm7, [r10 + 96]
    movaps xmm8, [r10 + 112]
    movaps xmm9, [r10 + 128]
    movaps xmm10, [r10 + 144]
    movaps xmm11, [r10 + 160]
    movaps xmm12, [r10 + 176]
    movaps xmm13, [r10 + 192]
    movaps xmm14, [r10 + 208]
    movaps xmm15, [r10 + 224]
    mov rsp, [r10 + 0]
    ret

    .global orbita_x86_64_enter_ring3
orbita_x86_64_enter_ring3:
    # rcx = user rip, rdx = user rsp (Win64 args). Returns to its caller
    # only when a kernel-side finish_ring3() ends ring-3 execution.
    # Nested executions use the next 256-byte context slot.
    mov r10, [rip + orbita_ring3_context]
    lea r11, [rip + orbita_ring3_context_slots_end]
    cmp r10, r11
    jae orbita_ring3_context_overflow
    add qword ptr [rip + orbita_ring3_context], 256
    mov [r10 + 0], rsp
    mov [r10 + 8], rdi
    mov [r10 + 16], rsi
    mov [r10 + 24], rbx
    mov [r10 + 32], rbp
    mov [r10 + 40], r12
    mov [r10 + 48], r13
    mov [r10 + 56], r14
    mov [r10 + 64], r15
    movaps [r10 + 80], xmm6
    movaps [r10 + 96], xmm7
    movaps [r10 + 112], xmm8
    movaps [r10 + 128], xmm9
    movaps [r10 + 144], xmm10
    movaps [r10 + 160], xmm11
    movaps [r10 + 176], xmm12
    movaps [r10 + 192], xmm13
    movaps [r10 + 208], xmm14
    movaps [r10 + 224], xmm15
    cmp qword ptr [rip + orbita_switch_target], 0
    jne orbita_resume_frame
    push 0x23           # user SS
    push rdx            # user RSP
    push 0x202          # RFLAGS: interrupts enabled
    push 0x2B           # user CS
    push rcx            # user RIP
    iretq
orbita_ring3_context_overflow:
    cli
orbita_ring3_context_halt:
    hlt
    jmp orbita_ring3_context_halt
    "#,
    stack_bytes = const KERNEL_STACK_BYTES,
    tick = sym crate::user_timer::TICK,
);

unsafe extern "C" {
    fn orbita_x86_64_syscall_entry() -> !;
    fn orbita_x86_64_enter_ring3(user_rip: u64, user_rsp: u64) -> u64;
    fn orbita_x86_64_ring3_kill_restore() -> !;
    /// Finish flag shared with the syscall asm epilogue — MUST be the
    /// same storage the asm reads (a Rust-side twin stays invisible to
    /// the asm and silently breaks the unwind; this bit us in portion 6).
    static mut orbita_ring3_finished: u64;
    /// Ring-0 syscall-return selector shared with the asm epilogue.
    static mut orbita_syscall_ring0: u8;
    /// User stack pointer saved by the current syscall entry.
    static mut orbita_syscall_user_rsp: u64;
    /// Top of the kernel stack used by syscall entry.
    static mut orbita_syscall_kernel_stack_ptr: u64;
    /// Complete user frame captured by the asm entry path.
    static mut orbita_syscall_frame: ResumeFrame;
    /// Zero if idle, otherwise an aligned frame address. Bit 0 allows a
    /// synchronous context return to reuse an identical installed root.
    static mut orbita_switch_target: u64;
    /// Storage behind `orbita_switch_target`.
    static mut orbita_switch_frame: ResumeFrame;
}

/// Complete user frame captured at syscall entry or a ring-3 timer IRQ.
pub fn captured_frame() -> ResumeFrame {
    // SAFETY: single-CPU entry path; the asm writes the static before the
    // dispatcher runs and interrupts stay disabled in the kernel.
    unsafe { orbita_syscall_frame }
}

/// Service a syscall captured by a worker after it stopped executing user code.
/// Reports whether the dispatcher requested an unwind (exit or blocked view).
///
/// # Safety
/// Only the BSP, outside its user trampoline, with interrupts disabled and
/// the calling process's address space and ABI state installed.
pub unsafe fn dispatch_stopped(frame: &mut ResumeFrame) -> bool {
    unsafe {
        debug_assert!(!switch_pending());
        orbita_syscall_frame = *frame;
        orbita_ring3_finished = 0;
        frame.rax = orbita_x86_64_syscall_dispatch(frame.rax, frame.rdi, frame.rsi, frame.rdx);
        let finished = orbita_ring3_finished != 0;
        orbita_ring3_finished = 0;
        finished
    }
}

/// Run the scheduler callback on an AP's stopped interrupt frame.
///
/// # Safety
/// The BSP must have installed the corresponding process state and disabled
/// interrupts. The callback uses the same rules as [`crate::user_timer::set_tick`].
pub unsafe fn tick_stopped(frame: &ResumeFrame, tick: extern "win64" fn()) -> bool {
    unsafe {
        debug_assert!(!switch_pending());
        orbita_syscall_frame = *frame;
        orbita_ring3_finished = 0;
        tick();
        let finished = orbita_ring3_finished != 0;
        orbita_ring3_finished = 0;
        finished
    }
}

/// Asks the asm epilogue to resume `frame` instead of the current process.
/// The frame is copied into static storage, so the caller keeps ownership of
/// its buffers and locks.
pub fn request_switch(frame: &ResumeFrame) {
    // SAFETY: single-CPU kernel; interrupts are disabled until `iretq`.
    unsafe {
        orbita_switch_frame = *frame;
        orbita_switch_target = core::ptr::addr_of!(orbita_switch_frame) as u64;
    }
}

/// Return to a user context inside a single process. The trampoline checks
/// the active CR3 before keeping any translations. A preempted frame taken
/// by [`take_pending_switch`] loses the hint and resumes via [`request_switch`].
///
/// # Safety
/// The BSP must own the stopped process with interrupts masked. Its current
/// root must be private, with every prior page-table edit already invalidated.
/// Do not use this for process switches, new images or COW transitions.
pub unsafe fn request_context_switch(frame: &ResumeFrame) {
    const _: () = assert!(core::mem::align_of::<ResumeFrame>() >= 2);
    request_switch(frame);
    // SAFETY: the aligned static frame belongs to this BSP dispatch.
    unsafe { orbita_switch_target |= 1 };
}

/// Whether a switch was requested for the current syscall.
pub fn switch_pending() -> bool {
    unsafe { orbita_switch_target != 0 }
}

/// Remove a preempted desktop process from the BSP's single resume slot.
/// A subsequent ring-3 entry must not resume a different process by mistake.
///
/// # Safety
/// Only the BSP may take the slot, with interrupts masked after ring-3 unwind.
pub unsafe fn take_pending_switch() -> Option<ResumeFrame> {
    if !switch_pending() { return None; }
    // SAFETY: the caller owns the inactive assembly trampoline.
    unsafe {
        orbita_switch_target = 0;
        Some(orbita_switch_frame)
    }
}

/// Sentinel returned by [`enter_ring3`] when the process was killed by a
/// user-mode CPU fault (see `kill_ring3_from_fault`). Low 32 bits map to
/// the conventional "killed by signal 11" exit code 139.
pub const FAULT_KILL_SENTINEL: u64 = 0xCAFE_F139;

/// Whether a ring-3 execution is currently active (Rust-side only — set
/// and cleared by the [`enter_ring3`] wrapper around the asm call).
static RING3_ACTIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether ring-3 code is executing right now (fault-handler input).
pub fn ring3_active() -> bool {
    RING3_ACTIVE.load(Ordering::SeqCst)
}

/// Kills the faulting ring-3 process: unwinds to the kernel context that
/// entered ring 3 with [`FAULT_KILL_SENTINEL`] as the exit code. Never
/// returns — called by the CPU-fault handler on user-mode faults.
///
/// # Safety
/// A ring-3 execution must be active (saved context exists).
pub unsafe fn kill_ring3_from_fault() -> ! {
    // SAFETY: caller guarantees an active ring-3 context to unwind to.
    unsafe { orbita_x86_64_ring3_kill_restore() }
}

/// User RSP saved by the current syscall entry (restored on return).
pub fn syscall_user_rsp() -> u64 {
    unsafe { orbita_syscall_user_rsp }
}

/// Overwrite the saved user RSP (nested execution restores the parent's).
pub fn set_syscall_user_rsp(value: u64) {
    unsafe { orbita_syscall_user_rsp = value };
}

/// Top of the kernel stack used by syscall entry.
pub fn kernel_stack_top() -> u64 {
    unsafe { orbita_syscall_kernel_stack_ptr }
}

/// Install a private kernel stack for a nested execution; returns the old top.
pub fn set_kernel_stack_top(value: u64) -> u64 {
    let previous = unsafe { orbita_syscall_kernel_stack_ptr };
    unsafe { orbita_syscall_kernel_stack_ptr = value };
    previous
}

/// Number of syscalls dispatched (telemetry).
static SYSCALL_COUNT: AtomicU64 = AtomicU64::new(0);

/// Kernel-registered syscall dispatcher (ABI v2 ops); the built-in
/// handler only covers the ring-3 self-test pair.
pub type Dispatch = fn(u64, u64, u64, u64) -> u64;
static DISPATCHER: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// Installs the kernel's syscall dispatcher (boot init). Passing `None`
/// restores the built-in self-test handler.
pub fn set_dispatcher(handler: Option<Dispatch>) {
    DISPATCHER.store(
        handler.map_or(core::ptr::null_mut(), |f| f as *mut ()),
        Ordering::SeqCst,
    );
}

/// Marks ring-3 execution as finished; the current syscall unwinds to the
/// kernel context that entered ring 3, with `exit_code` in `rax`.
pub fn finish_ring3(exit_code: u64) {
    // SAFETY: single-CPU boot; written here, read by the asm epilogue.
    unsafe { orbita_ring3_finished = exit_code | 1 };
}

/// Selects the ring-0 return path for syscalls: `SYSRET` always returns
/// to ring 3, so callers executing at CPL0 (pre-switch autoruns) must be
/// resumed through an IRETQ-to-CPL0 epilogue instead. The kernel brackets
/// every ring-0 exec with this flag.
pub fn set_ring0_syscalls(on: bool) {
    // SAFETY: single-CPU boot; written here, read by the asm epilogue.
    unsafe { orbita_syscall_ring0 = on as u8 };
}

/// v1 syscall dispatcher: delegates to the kernel dispatcher when
/// installed (ABI v2), otherwise serves the ring-3 self-test pair.
#[unsafe(no_mangle)]
unsafe extern "C" fn orbita_x86_64_syscall_dispatch(nr: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    SYSCALL_COUNT.fetch_add(1, Ordering::Relaxed);
    let raw = DISPATCHER.load(Ordering::SeqCst);
    if !raw.is_null() {
        let handler: Dispatch = unsafe { core::mem::transmute(raw) };
        return handler(nr, a1, a2, a3);
    }
    match nr {
        SYSCALL_ECHO => {
            let mut serial = crate::serial::SerialPort::com1();
            serial.write_line("ring3: syscall echo received (kernel side)");
            a1.wrapping_add(1)
        }
        SYSCALL_DONE => {
            let mut serial = crate::serial::SerialPort::com1();
            serial.write_line("ring3: done syscall — resuming kernel context");
            let status = roundtrip_status(a1, a2, a3);
            finish_ring3(status);
            status
        }
        _ => {
            let mut serial = crate::serial::SerialPort::com1();
            serial.write_line("ring3: unknown syscall ignored");
            u64::MAX
        }
    }
}

/// Programs STAR/LSTAR/FMASK and enables EFER.SCE.
pub fn install_syscall_gate() {
    // SAFETY: MSR writes during early single-CPU boot; EFER is modified
    // read-modify-write to keep the NXE state `abi::disable_nx` left.
    unsafe {
        // STAR: [47:32] — CS ядра для SYSCALL, [63:48] — база селекторов
        // SYSRET (user code32), [31:0] — EIP для 32-битного SYSCALL (0).
        // Раньше селектор пользователя лежал в [31:0]: TCG это прощает,
        // а Hyper-V (QEMU -accel whpx) отвечает #GP.
        msr::write(MSR_STAR, ((crate::gdt::USER_CODE32_SELECTOR as u64) << 48)
            | ((crate::gdt::KERNEL_CODE_SELECTOR as u64) << 32));
        msr::write(MSR_LSTAR, orbita_x86_64_syscall_entry as *const () as u64);
        // AMD also accepts SYSCALL directly in compatibility mode. Always
        // route it through the checked dispatcher. Win32 imports normally
        // switch to user code64 first, which also works on Intel.
        let id = core::arch::x86_64::__cpuid(0);
        if matches!((id.ebx, id.edx, id.ecx),
            (0x6874_7541, 0x6974_6e65, 0x444d_4163) | // AuthenticAMD
            (0x6f67_7948, 0x6e65_476e, 0x656e_6975)) // HygonGenuine
        {
            msr::write(MSR_CSTAR, orbita_x86_64_syscall_entry as *const () as u64);
        }
        msr::write(MSR_FMASK, SYSCALL_FLAG_MASK);
        let efer = msr::read(MSR_EFER);
        msr::write(MSR_EFER, efer | EFER_SCE);
    }
}

/// Enters ring 3 at `user_rip` with `user_rsp`. Returns only when a
/// kernel-side [`finish_ring3`] ends ring-3 execution (exit code) or the
/// process is killed by a user-mode CPU fault ([`FAULT_KILL_SENTINEL`]).
///
/// # Safety
/// Caller guarantees USER-mapped, executable code at `user_rip` and a
/// mapped, 16-byte aligned `user_rsp`, with the GDT/TSS installed.
pub unsafe fn enter_ring3(user_rip: u64, user_rsp: u64) -> u64 {
    let parent_active = RING3_ACTIVE.swap(true, Ordering::SeqCst);
    // SAFETY: see contract above; the finish/kill path resumes this frame.
    let code = unsafe { orbita_x86_64_enter_ring3(user_rip, user_rsp) };
    RING3_ACTIVE.store(parent_active, Ordering::SeqCst);
    code
}

/// Compatibility alias for the stage-A self-test entry point.
pub unsafe fn ring3_roundtrip(user_rip: u64, user_rsp: u64) -> u64 {
    unsafe { enter_ring3(user_rip, user_rsp) }
}

/// Syscalls dispatched since boot (boot log telemetry).
pub fn syscall_count() -> u64 {
    SYSCALL_COUNT.load(Ordering::Relaxed)
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn sysret_selectors_are_valid_for_a_later_iret() {
        let base = crate::gdt::USER_CODE32_SELECTOR;
        assert_eq!(base & 3, 3);
        assert_eq!(base + 8, 0x23);
        assert_eq!(base + 16, 0x2b);
        assert_eq!(roundtrip_status(0x23, 0x2b, 0x5a3c_c35b), 0);
        assert_eq!(roundtrip_status(0x20, 0x2b, 0x5a3c_c35b), 1);
        assert_eq!(roundtrip_status(0x23, 0x28, 0x5a3c_c35b), 2);
        assert_eq!(roundtrip_status(0x23, 0x2b, 0), 4);
    }

    #[test]
    fn desktop_switch_is_taken_only_once() {
        let mut frame = ResumeFrame::zeroed();
        frame.cr3 = 0x32000;
        frame.fpu[42] = 71;
        request_switch(&frame);
        // SAFETY: no assembly dispatcher is active in the host test.
        let saved = unsafe { take_pending_switch() }.unwrap();
        assert_eq!((saved.cr3, saved.fpu[42]), (0x32000, 71));
        assert!(!switch_pending());
        assert!(unsafe { take_pending_switch() }.is_none());
        // Exercise both publication paths in one test. They share the BSP
        // slot, and no assembly dispatcher runs in this host test.
        unsafe {
            let ptr = core::ptr::addr_of!(orbita_switch_frame) as u64;
            assert_eq!(ptr & 15, 0);
            request_context_switch(&frame);
            assert_eq!({ orbita_switch_target }, ptr | 1);
            let pending = take_pending_switch().unwrap();
            assert!(!switch_pending());
            assert_eq!((pending.cr3, pending.fpu[42]), (frame.cr3, 71));
            request_switch(&pending);
            assert_eq!({ orbita_switch_target }, ptr);
            assert_eq!(take_pending_switch().unwrap().cr3, frame.cr3);
            assert!(!switch_pending());
        }
    }

    #[test]
    fn resume_frame_offsets_are_stable() {
        use core::mem::{align_of, offset_of, size_of};
        assert_eq!(offset_of!(ResumeFrame, cr3), 0);
        assert_eq!(offset_of!(ResumeFrame, rax), 8);
        assert_eq!(offset_of!(ResumeFrame, rbp), 56);
        assert_eq!(offset_of!(ResumeFrame, r15), 120);
        assert_eq!(offset_of!(ResumeFrame, rip), 128);
        assert_eq!(offset_of!(ResumeFrame, rflags), 136);
        assert_eq!(offset_of!(ResumeFrame, rsp), 144);
        assert_eq!(offset_of!(ResumeFrame, code32), 152);
        assert_eq!(offset_of!(ResumeFrame, fpu), RESUME_FRAME_FPU_OFFSET);
        assert_eq!(RESUME_FRAME_FPU_OFFSET, 160);
        assert_eq!(offset_of!(ResumeFrame, fpu) % 16, 0);
        assert_eq!(align_of::<ResumeFrame>(), 16);
        assert_eq!(size_of::<ResumeFrame>(), 672);
    }

    #[test]
    fn resume_frame_roundtrips_fields() {
        let mut frame = ResumeFrame::zeroed();
        frame.cr3 = 0x1234_5000;
        frame.rip = 0x1000_0010;
        frame.rsp = 0x1030_0000;
        frame.rflags = 0x202;
        frame.rax = 42;
        frame.r15 = u64::MAX;
        frame.fpu[0] = 0x7f;
        assert_eq!(frame.cr3, 0x1234_5000);
        assert_eq!(frame.rip, 0x1000_0010);
        assert_eq!(frame.rsp, 0x1030_0000);
        assert_eq!(frame.rax, 42);
        assert_eq!(frame.r15, u64::MAX);
        assert_eq!(frame.fpu[0], 0x7f);
    }
}
