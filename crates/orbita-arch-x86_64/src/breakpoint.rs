//! The BSP's DPL3 interrupt gate. A software breakpoint has no error
//! code. The hardware return RIP already follows the trapping instruction.
use core::sync::atomic::{AtomicU64, Ordering};

static STOP: AtomicU64 = AtomicU64::new(0);

// A CPL3 interrupt starts with five words on the aligned TSS stack.
// Save Win64 volatile registers and the complete vector image while
// checking ownership. The common stop path sees the original user state.
const SCRATCH: usize = 32 + crate::cpu::VECTOR_BYTES;
const _: () = assert!((5 * 8 + 7 * 8 + SCRATCH).is_multiple_of(16));

vector_asm!(
    r#"
    .global orbita_x86_64_breakpoint_stub
orbita_x86_64_breakpoint_stub:
    cmp word ptr [rsp + 8], {cs64}
    jne 2f
    cmp qword ptr [rip + {stop}], 0
    je 2f
    push rax
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    sub rsp, {scratch}
    orb_save_vectors rsp, 32
    orb_kernel_fp_env
    cld
    call qword ptr [rip + {stop}]
    orb_restore_vectors rsp, 32
    test al, al
    lea rsp, [rsp + {scratch}]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rax
    jnz orbita_interrupt_stop
2:
    # No usable desktop owner. Use the ordinary fault policy.
    push 0
    mov rcx, 3
    mov rdx, rsp
    cld
    orb_kernel_fp_env
    sub rsp, 32
    call orbita_x86_64_on_cpu_fault
    ud2
    "#,
    cs64 = const crate::gdt::USER_CODE64_SELECTOR,
    stop = sym STOP,
    scratch = const SCRATCH,
);

unsafe extern "C" {
    fn orbita_x86_64_breakpoint_stub() -> !;
}

/// Entry address for the BSP's vector 3 interrupt gate.
pub fn stub_addr() -> u64 {
    orbita_x86_64_breakpoint_stub as *const () as usize as u64
}

/// Install the ownership check for a 64-bit ring-3 breakpoint.
///
/// # Safety
/// Call once on the BSP with interrupts disabled before user entry. The
/// check must be nonblocking and must not touch user memory. A true result
/// permits a full register capture and return to the active kernel caller.
/// The caller must deliver the trap or terminate the process before reentry.
pub unsafe fn install(check: extern "win64" fn() -> bool) {
    STOP.store(check as usize as u64, Ordering::Release);
}
