//! Exercise the production BSP calibration and compare a two-second
//! interval against the QEMU host. Only test timings leave the guest.
#![no_std]
#![no_main]

use core::{
    arch::{asm, x86_64::_rdtsc},
    panic::PanicInfo,
};
use orbita_arch_x86_64::tsc::{self, Source};

// Other parts of the architecture crate use alloc. Calibration must
// remain usable during early boot, before a heap has been installed.
struct NoHeap;

// SAFETY: this allocator never returns storage. The test stops if
// calibration or its diagnostics try to allocate any memory.
unsafe impl core::alloc::GlobalAlloc for NoHeap {
    unsafe fn alloc(&self, _: core::alloc::Layout) -> *mut u8 {
        exit(6)
    }
    unsafe fn dealloc(&self, _: *mut u8, _: core::alloc::Layout) {
        exit(7)
    }
}

#[global_allocator]
static HEAP: NoHeap = NoHeap;

fn write(bytes: &[u8]) {
    for &byte in bytes {
        // SAFETY: this test VM has an isa-debugcon at e9.
        unsafe { asm!("out dx,al", in("dx") 0xe9u16, in("al") byte, options(nostack, nomem)) };
    }
}

fn exit(status: u8) -> ! {
    // SAFETY: this test VM has an isa-debug-exit at f4.
    unsafe { asm!("out dx,al", in("dx") 0xf4u16, in("al") status, options(nostack, nomem)) };
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(4)
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(_: usize, _: usize) -> usize {
    // SAFETY: standalone BSP-only proof. No other user of PIT channel two,
    // no firmware calls after entry and the VM exits through the debug port.
    unsafe { asm!("cli", options(nostack, nomem)) };
    let mut hz = 0;
    write(b"CLK1");
    for _ in 0..9 {
        // SAFETY: exclusive channel ownership as above.
        let rate = unsafe { tsc::calibrate() };
        write(&[match rate.source {
            Source::Crystal => b'C',
            Source::Pit => b'P',
            Source::Estimate => b'E',
        }]);
        hz = rate.hz;
        write(&hz.to_le_bytes());
    }
    write(b"[");
    // SAFETY: CPL0 on x86-64, TSC available and readable.
    let start = unsafe { _rdtsc() };
    while unsafe { _rdtsc() }.wrapping_sub(start) < 2 * hz {
        core::hint::spin_loop();
    }
    write(b"]");
    exit(0)
}
