//! Single-threaded Orbita startup and runtime support for an experimental std.

use crate::alloc::Layout;
use crate::arch::{asm, global_asm};
use crate::mem::MaybeUninit;
use crate::ptr::{addr_of_mut, null_mut};

const HEAP_SIZE: usize = 256 * 1024;

#[repr(align(4096))]
struct Heap([MaybeUninit<u8>; HEAP_SIZE]);
static mut HEAP: Heap = Heap([MaybeUninit::uninit(); HEAP_SIZE]);
// The target is deliberately single-threaded. std selects no-thread TLS.
static mut USED: usize = 0;

#[repr(C)]
struct Request {
    op: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    ret: u64,
}

#[unsafe(no_mangle)]
pub extern "C" fn __orbita_request(op: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    let mut req = Request {
        op,
        a1,
        a2,
        a3,
        a4: 0,
        ret: 0,
    };
    let result: u64;
    // SAFETY: The v2 ABI receives the request from the guest stack in rdi.
    // The synchronous gate preserves nonvolatile registers and validates the
    // pointer. All Win64 volatile GPRs clobbered by the gate are declared.
    unsafe {
        asm!("syscall", inlateout("rax") op => result,
            in("rdi") &mut req, out("rcx") _, out("rdx") _, out("r8") _,
            out("r9") _, out("r10") _, out("r11") _, options(nostack));
    }
    result
}

/// A call is a single complete UTF-8 console record, not a byte-stream write.
#[unsafe(no_mangle)]
pub extern "C" fn __orbita_console_line(bytes: *const u8, len: usize) -> i32 {
    __orbita_request(1, bytes as u64, len as u64, 0) as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn __orbita_report_exit(code: i32) -> i32 {
    let _ = __orbita_request(11, u64::from(code as u32), 0, 0);
    code // The legacy trusted package boot path also calls the ELF entry as a normal function.
}

#[unsafe(no_mangle)]
pub extern "C" fn __orbita_app_exit(code: i32) -> ! {
    let _ = __orbita_report_exit(code);
    core::intrinsics::abort_immediate();
}

global_asm!(
    ".section .text._start, \"ax\", @progbits",
    ".global _start",
    ".type _start, @function",
    "_start:",
    "push rbp",
    "mov rbp, rsp",
    "and rsp, -16",
    "xor edi, edi",
    "xor esi, esi",
    "call main",
    "mov edi, eax",
    "call __orbita_report_exit",
    "mov rsp, rbp",
    "pop rbp",
    "ret",
    ".size _start, .-_start",
);

/// Allocates from the app-local bump arena; exhaustion is explicit.
pub unsafe fn alloc(layout: Layout) -> *mut u8 {
    if layout.align() > 4096 {
        return null_mut();
    }
    // SAFETY: no threads or asynchronous re-entry are supported.
    let used = unsafe { USED };
    let Some(start) = used.checked_add(layout.align() - 1) else {
        return null_mut();
    };
    let start = start & !(layout.align() - 1);
    let Some(end) = start.checked_add(layout.size()) else {
        return null_mut();
    };
    if end > HEAP_SIZE {
        return null_mut();
    }
    // SAFETY: the new range is aligned, disjoint, and fully contained.
    unsafe {
        USED = end;
        addr_of_mut!(HEAP.0).cast::<u8>().add(start)
    }
}

/// The process owns the arena until exit; no allocation can be reused.
pub unsafe fn dealloc(_ptr: *mut u8, _layout: Layout) {}

/// Copies the initialized prefix on successful reallocation.
pub unsafe fn realloc(ptr: *mut u8, old: Layout, size: usize) -> *mut u8 {
    // SAFETY: caller observes the GlobalAlloc reallocation contract.
    unsafe { super::realloc_fallback(ptr, old, size) }
}

/// Grants a new zero-filled range on success.
pub unsafe fn alloc_zeroed(layout: Layout) -> *mut u8 {
    // SAFETY: follows alloc's arena contract; zeroes only the new range.
    unsafe {
        let p = alloc(layout);
        if !p.is_null() {
            p.write_bytes(0, layout.size());
        }
        p
    }
}
