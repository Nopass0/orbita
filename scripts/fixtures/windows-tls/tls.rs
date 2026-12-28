//! Console-only Win64 test with one compiler-generated TLS variable.
#![no_std]
#![feature(thread_local)]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};

core::arch::global_asm!(
    ".section .tls$AAA,\"dw\"",
    ".globl orb_start",
    "orb_start:",
    ".quad 0",
    ".section .tls$ZZZ,\"dw\"",
    ".globl orb_end",
    "orb_end:",
    ".quad 0",
    ".section .data,\"dw\"",
    ".p2align 2",
    ".globl _tls_index",
    "_tls_index:",
    ".long 0xffffffff",
    ".section .rdata,\"dr\"",
    ".p2align 3",
    ".globl _tls_used",
    "_tls_used:",
    ".quad orb_start",
    ".quad orb_end",
    ".quad _tls_index",
    ".quad orb_callbacks",
    ".long 16",
    ".long 0",
    "orb_callbacks:",
    ".quad 0",
);

#[thread_local]
#[unsafe(link_section = ".tls$ORB")]
static mut VALUE: u64 = 0x1a2b_3c4d_5e6f_0708;

unsafe extern "system" {
    fn GetStdHandle(index: i32) -> usize;
    fn WriteFile(h: usize, text: *const u8, len: u32, done: &mut u32, overlap: usize) -> i32;
    fn ExitProcess(code: u32) -> !;
}

#[inline(never)]
fn current_block() -> *mut u64 {
    let vector: *const *mut u64;
    let teb: *const *const *mut u64;
    // SAFETY: this Win64-only fixture uses the same TEB layout required
    // by #[thread_local]. No target code executes during the host build.
    unsafe {
        core::arch::asm!(
            "mov {vec}, gs:[0x58]",
            "mov {base}, gs:[0x30]",
            vec = out(reg) vector,
            base = out(reg) teb,
            options(nostack, preserves_flags)
        );
        if vector.is_null() || teb.is_null() || read_volatile(teb.add(11)) != vector {
            ExitProcess(24);
        }
        read_volatile(vector)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    let mut written = 0;
    // SAFETY: the loader initialized the private block and the program is
    // single threaded. This synchronous write uses a static byte string.
    unsafe {
        let block = current_block();
        // The raw template contains the leading marker and value. The
        // following 16 bytes are SizeOfZeroFill in the TLS directory.
        if block.is_null()
            || block.add(1) != addr_of_mut!(VALUE)
            || read_volatile(block.add(2)) != 0
            || read_volatile(block.add(3)) != 0
        {
            ExitProcess(25);
        }
        write_volatile(block.add(3), 901);
        let data = addr_of_mut!(VALUE);
        if read_volatile(data) != 0x1a2b_3c4d_5e6f_0708 {
            ExitProcess(21);
        }
        write_volatile(data, 0x7f);
        let h = GetStdHandle(-11);
        let after = current_block();
        if after != block
            || read_volatile(after.add(3)) != 901
            || read_volatile(addr_of_mut!(VALUE)) != 0x7f
        {
            ExitProcess(22);
        }
        let line = b"STATIC_TLS_OK\n";
        if WriteFile(h, line.as_ptr(), line.len() as u32, &mut written, 0) == 0
            || written != line.len() as u32
        {
            ExitProcess(23);
        }
        ExitProcess(0);
    }
}
