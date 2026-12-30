//! Private execution stack for the bootstrap processor after UEFI handoff.
//! References into the original loader frame stay live. That descriptor is
//! still reserved even after switching to the kernel's own stack.

use core::{arch::asm, mem::ManuallyDrop, ptr};

pub(crate) const BYTES: usize = 512 * 1024;

#[repr(C, align(4096))]
struct Storage([u8; BYTES]);

// Never borrow this static. It becomes stack storage exactly once on the BSP.
static mut STACK: Storage = Storage([0; BYTES]);

pub(crate) fn top() -> u64 {
    ptr::addr_of!(STACK) as u64 + BYTES as u64
}

// Use an explicit ABI on host and firmware alike. The caller reserved the
// 32-byte home area, and RSP was aligned to 16 before CALL.
unsafe extern "win64" fn start<F: FnOnce()>(body: *mut F) -> ! {
    // SAFETY: enter supplied the unique pointer to the live loader frame.
    // It never returns to that frame and transfers the value exactly once.
    let callback = unsafe { body.read() };
    callback();
    crate::cpu::halt_forever()
}

/// Run the remainder of the kernel on the dedicated BSP stack.
///
/// # Safety
///
/// Invoke once on the bootstrap processor after ExitBootServices, with the
/// entire kernel image mapped and the loader stack permanently retained.
/// The callback must not unwind or return. No other processor may use this
/// stack, including during a page table switch.
pub unsafe fn enter<F: FnOnce()>(body: F) -> ! {
    let mut body = ManuallyDrop::new(body);
    let source = ptr::from_mut(&mut *body);
    // SAFETY: STACK has a page-aligned top and lives for the whole boot.
    // No code after the call may access the old stack slot again. Preserve
    // the closure in memory, including any borrows into the original frame.
    unsafe {
        asm!(
            "mov rsp, {top}",
            "sub rsp, 32",
            "call {start}",
            top = in(reg) top(),
            start = sym start::<F>,
            in("rcx") source,
            options(noreturn),
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    extern crate std;
    use super::*;
    use std::{env, process};

    #[test]
    fn transfers_live_frame_to_an_aligned_kernel_stack() {
        // A successful switch cannot return to the harness. Use an isolated
        // process and a distinctive status so a mismatched test name fails.
        const CHILD: &str = "ORBITA_ARCH_STACK_CHILD";
        const PASS: i32 = 73;
        if env::var_os(CHILD).is_some() {
            let marker = core::hint::black_box(0x4f52_4249_5441_u64);
            let original = &marker;
            let base = top() - BYTES as u64;
            let old = ptr::from_ref(original) as u64;
            let payload = std::boxed::Box::new([9_u8; 17]);
            let callback = move || {
                #[repr(align(64))]
                struct Local([u8; 1024]);
                let local = Local([payload[0]; 1024]);
                let address = core::hint::black_box(ptr::from_ref(&local)) as u64;
                let valid = top() % 4096 == 0
                    && !(base..top()).contains(&old)
                    && address >= base
                    && address + 1024 <= top()
                    && address % 64 == 0
                    && local.0[1023] == 9
                    && *core::hint::black_box(original) == 0x4f52_4249_5441;
                drop(payload);
                process::exit(if valid { PASS } else { 74 });
            };
            // SAFETY: this process uses the static once. Its original stack
            // remains mapped through process::exit and it never unwinds.
            unsafe { enter(callback) }
        }
        let status = process::Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "bsp_stack::tests::transfers_live_frame_to_an_aligned_kernel_stack",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(PASS));
    }
}
