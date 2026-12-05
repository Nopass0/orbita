//! `syscall`/`sysret` gate (stage A, roadmap A.5).
//!
//! v1 contract (single CPU, no per-CPU GS yet — documented limitation):
//!
//! * user → kernel: `rax` = syscall number, args in `rdi`, `rsi`, `rdx`
//!   (SysV side of the SDK); `rcx`/`r11` carry the return
//!   `rip`/`rflags` (hardware convention).
//! * kernel → user: result in `rax`. The syscall instruction is not a
//!   Win64 function call: preserve the application's SSE registers across
//!   the dispatcher. The current x86-64 target uses SSE2, not AVX.
//! * STAR: kernel CS `0x08`, user base `0x18` → SYSRET loads
//!   `CS=0x2B`, `SS=0x23` (matches [`crate::gdt`]).
//! * FMASK clears IF for the whole kernel side of the gate.
//!
//! The gate installs a dedicated kernel stack (TSS.rsp0 points at the
//! same buffer, so interrupts from ring 3 land on a valid stack).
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
const MSR_FMASK: u32 = 0xC000_0084;
const MSR_EFER: u32 = 0xC000_0080;
/// EFER bit 0: SYSCALL/SYSRET enable.
const EFER_SCE: u64 = 1;
/// Flags cleared on syscall entry: IF + the always-1 bit.
const SYSCALL_FLAG_MASK: u64 = 0x202;

/// Test syscall: echoes `a1 + 1` back to ring 3.
pub const SYSCALL_ECHO: u64 = 0x1000;
/// Test syscall: finishes the ring-3 self-test, resumes the kernel.
pub const SYSCALL_DONE: u64 = 0x1001;

global_asm!(
    r#"
    .section .bss
    .align 16
orbita_syscall_kernel_stack:
    .zero 16384
orbita_syscall_kernel_stack_end:
    .align 8
.if {resume_probe}
    .global orbita_syscall_user_rsp
    .endif
orbita_syscall_user_rsp:
    .zero 8
    .align 8
orbita_ring3_saved_krsp:
    .zero 8
    .align 8
    .global orbita_ring3_finished
orbita_ring3_finished:
    .zero 8
    .align 8
    .global orbita_syscall_ring0
orbita_syscall_ring0:
    .zero 1
    .align 8
orbita_ring3_saved_rdi:
    .zero 8
    .align 8
orbita_ring3_saved_rsi:
    .zero 8
    .align 8
orbita_ring3_saved_rbx:
    .zero 8
    .align 8
orbita_ring3_saved_rbp:
    .zero 8
    .align 8
orbita_ring3_saved_r12:
    .zero 8
    .align 8
orbita_ring3_saved_r13:
    .zero 8
    .align 8
orbita_ring3_saved_r14:
    .zero 8
    .align 8
orbita_ring3_saved_r15:
    .zero 8
    .align 16
orbita_xmm_save:
    .zero 160
    .if {resume_probe}
    .align 16
orbita_probe_kernel_fx:
    .zero 512
orbita_probe_user_fx:
    .zero 512
orbita_probe_gprs:
    .zero 96
    .global orbita_probe_user_rip
orbita_probe_user_rip:
    .zero 8
    .global orbita_probe_user_flags
orbita_probe_user_flags:
    .zero 8
    .global orbita_probe_state
orbita_probe_state:
    .zero 1
    .endif
    .section .text

    # Kill path for user-mode CPU faults (roadmap A.7): the fault handler
    # detects CS.RPL=3 with a ring-3 execution active and tail-calls here
    # instead of halting. Same context restore as the EXIT unwind, with
    # the fault sentinel as the returned exit code. The full Win64
    # callee-saved set is restored explicitly: the unwind skips the fault
    # handler's own epilogue, so its working registers must not leak.
    .global orbita_x86_64_ring3_kill_restore
orbita_x86_64_ring3_kill_restore:
    .if {resume_probe}
    # 1 = first execution, 2 = suspended, 3 = resuming. The suspension
    # path already restored host FP state and must retain its saved frame.
    cmp byte ptr [rip + orbita_probe_state], 1
    je 91f
    cmp byte ptr [rip + orbita_probe_state], 3
    jne 92f
91:
    fxrstor64 [rip + orbita_probe_kernel_fx]
    mov byte ptr [rip + orbita_probe_state], 0
92:
    .endif
    mov qword ptr [rip + orbita_ring3_finished], 0
    mov rdi, [rip + orbita_ring3_saved_rdi]
    mov rsi, [rip + orbita_ring3_saved_rsi]
    mov rbx, [rip + orbita_ring3_saved_rbx]
    mov rbp, [rip + orbita_ring3_saved_rbp]
    mov r12, [rip + orbita_ring3_saved_r12]
    mov r13, [rip + orbita_ring3_saved_r13]
    mov r14, [rip + orbita_ring3_saved_r14]
    mov r15, [rip + orbita_ring3_saved_r15]
    movaps xmm6, [rip + orbita_xmm_save + 0]
    movaps xmm7, [rip + orbita_xmm_save + 16]
    movaps xmm8, [rip + orbita_xmm_save + 32]
    movaps xmm9, [rip + orbita_xmm_save + 48]
    movaps xmm10, [rip + orbita_xmm_save + 64]
    movaps xmm11, [rip + orbita_xmm_save + 80]
    movaps xmm12, [rip + orbita_xmm_save + 96]
    movaps xmm13, [rip + orbita_xmm_save + 112]
    movaps xmm14, [rip + orbita_xmm_save + 128]
    movaps xmm15, [rip + orbita_xmm_save + 144]
    mov rsp, [rip + orbita_ring3_saved_krsp]
    mov rax, 0xCAFEF139
    ret

    .global orbita_x86_64_syscall_entry
orbita_x86_64_syscall_entry:
    # rax = nr, rdi/rsi/rdx = args (SysV), rcx = user rip, r11 = user rflags.
    mov [rip + orbita_syscall_user_rsp], rsp
    lea rsp, [rip + orbita_syscall_kernel_stack_end]
    .if {resume_probe}
    # Only the trusted boot fixture arms this alternate return path.
    cmp byte ptr [rip + orbita_probe_state], 1
    jne 93f
    cmp rax, 0x1002
    jne 93f
    cmp byte ptr [rip + orbita_syscall_ring0], 0
    jne 93f
    mov [rip + orbita_probe_user_rip], rcx
    mov [rip + orbita_probe_user_flags], r11
    mov [rip + orbita_probe_gprs + 0], rbx
    mov [rip + orbita_probe_gprs + 8], rbp
    mov [rip + orbita_probe_gprs + 16], rdi
    mov [rip + orbita_probe_gprs + 24], rsi
    mov [rip + orbita_probe_gprs + 32], rdx
    mov [rip + orbita_probe_gprs + 40], r8
    mov [rip + orbita_probe_gprs + 48], r9
    mov [rip + orbita_probe_gprs + 56], r10
    mov [rip + orbita_probe_gprs + 64], r12
    mov [rip + orbita_probe_gprs + 72], r13
    mov [rip + orbita_probe_gprs + 80], r14
    mov [rip + orbita_probe_gprs + 88], r15
    fxsave64 [rip + orbita_probe_user_fx]
    fxrstor64 [rip + orbita_probe_kernel_fx]
    mov byte ptr [rip + orbita_probe_state], 2
    mov eax, 0xCAFEF152
    jmp orbita_syscall_done_path
93:
    .endif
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
orbita_syscall_done_path:
    .if {resume_probe}
    # 1 = first execution, 2 = suspended, 3 = resuming. The suspension
    # path already restored host FP state and must retain its saved frame.
    cmp byte ptr [rip + orbita_probe_state], 1
    je 91f
    cmp byte ptr [rip + orbita_probe_state], 3
    jne 92f
91:
    fxrstor64 [rip + orbita_probe_kernel_fx]
    mov byte ptr [rip + orbita_probe_state], 0
92:
    .endif
    # Ring-3 execution finished (EXIT syscall / self-test DONE): resume
    # the kernel context that entered ring 3. RDI/RSI and XMM6-15 are
    # Win64-callee-saved but SysV-volatile (the application clobbers
    # them); the GPR callee-saved set is restored explicitly too —
    # symmetric with the kill path and robust against any handler
    # codegen (rax = exit code).
    mov qword ptr [rip + orbita_ring3_finished], 0
    mov rdi, [rip + orbita_ring3_saved_rdi]
    mov rsi, [rip + orbita_ring3_saved_rsi]
    mov rbx, [rip + orbita_ring3_saved_rbx]
    mov rbp, [rip + orbita_ring3_saved_rbp]
    mov r12, [rip + orbita_ring3_saved_r12]
    mov r13, [rip + orbita_ring3_saved_r13]
    mov r14, [rip + orbita_ring3_saved_r14]
    mov r15, [rip + orbita_ring3_saved_r15]
    movaps xmm6, [rip + orbita_xmm_save + 0]
    movaps xmm7, [rip + orbita_xmm_save + 16]
    movaps xmm8, [rip + orbita_xmm_save + 32]
    movaps xmm9, [rip + orbita_xmm_save + 48]
    movaps xmm10, [rip + orbita_xmm_save + 64]
    movaps xmm11, [rip + orbita_xmm_save + 80]
    movaps xmm12, [rip + orbita_xmm_save + 96]
    movaps xmm13, [rip + orbita_xmm_save + 112]
    movaps xmm14, [rip + orbita_xmm_save + 128]
    movaps xmm15, [rip + orbita_xmm_save + 144]
    mov rsp, [rip + orbita_ring3_saved_krsp]
    ret

    .global orbita_x86_64_enter_ring3
orbita_x86_64_enter_ring3:
    # rcx = user rip, rdx = user rsp (Win64 args). Returns to its caller
    # only when a kernel-side finish_ring3() ends ring-3 execution.
    mov [rip + orbita_ring3_saved_krsp], rsp
    mov [rip + orbita_ring3_saved_rdi], rdi
    mov [rip + orbita_ring3_saved_rsi], rsi
    mov [rip + orbita_ring3_saved_rbx], rbx
    mov [rip + orbita_ring3_saved_rbp], rbp
    mov [rip + orbita_ring3_saved_r12], r12
    mov [rip + orbita_ring3_saved_r13], r13
    mov [rip + orbita_ring3_saved_r14], r14
    mov [rip + orbita_ring3_saved_r15], r15
    movaps [rip + orbita_xmm_save + 0], xmm6
    movaps [rip + orbita_xmm_save + 16], xmm7
    movaps [rip + orbita_xmm_save + 32], xmm8
    movaps [rip + orbita_xmm_save + 48], xmm9
    movaps [rip + orbita_xmm_save + 64], xmm10
    movaps [rip + orbita_xmm_save + 80], xmm11
    movaps [rip + orbita_xmm_save + 96], xmm12
    movaps [rip + orbita_xmm_save + 112], xmm13
    movaps [rip + orbita_xmm_save + 128], xmm14
    movaps [rip + orbita_xmm_save + 144], xmm15
    .if {resume_probe}
    cmp byte ptr [rip + orbita_probe_state], 0
    je 94f
    fxsave64 [rip + orbita_probe_kernel_fx]
    cmp byte ptr [rip + orbita_probe_state], 3
    jne 94f
    # Resume uses the fixed user selectors and kernel-validated frame.
    push 0x23
    push rdx
    push r8
    push 0x2B
    push rcx
    fxrstor64 [rip + orbita_probe_user_fx]
    mov rbx, [rip + orbita_probe_gprs + 0]
    mov rbp, [rip + orbita_probe_gprs + 8]
    mov rdi, [rip + orbita_probe_gprs + 16]
    mov rsi, [rip + orbita_probe_gprs + 24]
    mov rdx, [rip + orbita_probe_gprs + 32]
    mov r8, [rip + orbita_probe_gprs + 40]
    mov r9, [rip + orbita_probe_gprs + 48]
    mov r10, [rip + orbita_probe_gprs + 56]
    mov r12, [rip + orbita_probe_gprs + 64]
    mov r13, [rip + orbita_probe_gprs + 72]
    mov r14, [rip + orbita_probe_gprs + 80]
    mov r15, [rip + orbita_probe_gprs + 88]
    # SYSCALL clobbers RCX/R11 by contract; return success in RAX.
    xor eax, eax
    iretq
94:
    .endif
    push 0x23           # user SS
    push rdx            # user RSP
    push 0x202          # RFLAGS: interrupts enabled
    push 0x2B           # user CS
    push rcx            # user RIP
    iretq

    .if {resume_probe}
    .global orbita_resume_test_start
orbita_resume_test_start:
    push 0x42
    mov rbx, 111
    mov rdi, 222
    mov r8, 333
    mov r12, 444
    mov r15, 555
    movq xmm0, r12
    movq xmm15, r15
    mov eax, 0x1002
    stc
    syscall
    jnc 95f
    test rax, rax
    jne 95f
    cmp rbx, 111
    jne 95f
    cmp rdi, 222
    jne 95f
    cmp r8, 333
    jne 95f
    cmp r12, 444
    jne 95f
    cmp r15, 555
    jne 95f
    movq rax, xmm0
    cmp rax, 444
    jne 95f
    movq rax, xmm15
    cmp rax, 555
    jne 95f
    pop rax
    cmp rax, 0x42
    jne 95f
    mov qword ptr [rsp - 16], 0x4f4b
95:
    mov eax, 0x1001
    syscall
    ud2
    .global orbita_resume_test_end
orbita_resume_test_end:
    .endif
    "#,
    resume_probe = const cfg!(all(feature = "resume-probe", target_os = "uefi")) as u8,
);

unsafe extern "C" {
    fn orbita_x86_64_syscall_entry() -> !;
    fn orbita_x86_64_enter_ring3(user_rip: u64, user_rsp: u64, rflags: u64) -> u64;
    fn orbita_x86_64_ring3_kill_restore() -> !;
    /// Finish flag shared with the syscall asm epilogue — MUST be the
    /// same storage the asm reads (a Rust-side twin stays invisible to
    /// the asm and silently breaks the unwind; this bit us in portion 6).
    static mut orbita_ring3_finished: u64;
    /// Ring-0 syscall-return selector shared with the asm epilogue.
    static mut orbita_syscall_ring0: u8;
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
            finish_ring3(0);
            0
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
    RING3_ACTIVE.store(true, Ordering::SeqCst);
    // SAFETY: see contract above; the finish/kill path resumes this frame.
    let code = unsafe { orbita_x86_64_enter_ring3(user_rip, user_rsp, 0x202) };
    RING3_ACTIVE.store(false, Ordering::SeqCst);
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

/// Single-session UEFI boot fixture, never armed by an application.
#[cfg(all(feature = "resume-probe", target_os = "uefi"))]
pub mod resume_probe {
    use core::ptr::{addr_of, addr_of_mut};
    use super::{RING3_ACTIVE, Ordering, enter_ring3};
    use crate::resume_draft::{ReturnFrame, UserRegions};

    unsafe extern "C" {
        static orbita_resume_test_start: u8;
        static orbita_resume_test_end: u8;
        static mut orbita_probe_state: u8;
        static orbita_probe_user_rip: u64;
        #[link_name = "orbita_syscall_user_rsp"]
        static orbita_probe_user_rsp: u64;
        static orbita_probe_user_flags: u64;
    }

    const PAUSED: u64 = 0xcafe_f152;

    /// Position-independent test payload, copied into the reserved user region.
    pub fn payload() -> &'static [u8] {
        let start = addr_of!(orbita_resume_test_start);
        let end = addr_of!(orbita_resume_test_end);
        let len = end as usize - start as usize;
        // SAFETY: both symbol addresses delimit one contiguous assembly blob.
        unsafe { core::slice::from_raw_parts(start, len) }
    }

    /// Enter the one-shot fixture and return its validated saved target.
    ///
    /// # Safety
    /// The boot kernel must own the mapping and the only executing user
    /// context. No other CPU may enter the syscall gate during the test.
    pub unsafe fn pause(regions: &UserRegions, rip: u64, rsp: u64) -> Option<ReturnFrame> {
        regions.frame(rip, rsp, 0).ok()?;
        unsafe { addr_of_mut!(orbita_probe_state).write_volatile(1); }
        let result = unsafe { enter_ring3(rip, rsp) };
        if result != PAUSED {
            unsafe { addr_of_mut!(orbita_probe_state).write_volatile(0); }
            return None;
        }
        let frame = unsafe {
            regions.frame(
                addr_of!(orbita_probe_user_rip).read_volatile(),
                addr_of!(orbita_probe_user_rsp).read_volatile(),
                addr_of!(orbita_probe_user_flags).read_volatile(),
            )
        };
        if frame.is_err() {
            unsafe { addr_of_mut!(orbita_probe_state).write_volatile(0); }
        }
        frame.ok()
    }

    /// Discard a suspended test when the caller cannot resume its mapping.
    ///
    /// # Safety
    /// No CPU or syscall path may be executing the probe; the exclusive
    /// owner of the single test context must be calling this method.
    pub unsafe fn discard_suspension() {
        if unsafe { addr_of!(orbita_probe_state).read_volatile() } == 2 {
            unsafe { addr_of_mut!(orbita_probe_state).write_volatile(0); }
        }
    }

    /// Resume the fixture once and return its normal or fault exit result.
    ///
    /// # Safety
    /// Use only the validated frame for the sole suspended test, under
    /// the same unchanged address space. The caller must serialize CPU entry.
    pub unsafe fn finish(frame: ReturnFrame) -> Option<u64> {
        if unsafe { addr_of!(orbita_probe_state).read_volatile() } != 2 {
            return None;
        }
        let [rip, _, flags, rsp, _] = frame.words();
        unsafe { addr_of_mut!(orbita_probe_state).write_volatile(3); }
        RING3_ACTIVE.store(true, Ordering::SeqCst);
        let result = unsafe { super::orbita_x86_64_enter_ring3(rip, rsp, flags) };
        RING3_ACTIVE.store(false, Ordering::SeqCst);
        unsafe { addr_of_mut!(orbita_probe_state).write_volatile(0); }
        Some(result)
    }
}
