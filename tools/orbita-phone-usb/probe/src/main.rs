//! Standalone QEMU-only AArch64 entry to the real board descriptor reader.
//! No Linux kernel, OS services, heap, UART or writes outside this image.
#![no_std]
#![no_main]

#[path = "../../../../crates/orbita-handset/src/board.rs"]
pub mod board;
#[path = "../../../../crates/orbita-handset/src/panel.rs"]
pub mod panel;
use board::sdm845::{self, Error};
use core::arch::{asm, global_asm};

const TREE: usize = 0x8200_0000;
const MAGIC: u64 = u64::from_le_bytes(*b"ORBDTB01");

// The primary entry accepts the firmware x0 argument. QEMU's generic
// loader uses a separate shim because it sets the PC but leaves x0 zero.
global_asm!(
    r#"
    .section .text.boot,"ax"
    .global _start
    _start:
        b entry
        nop
        .quad 0x80000
        .quad __extent
        .quad 0
        .quad 0, 0, 0
        .word 0x644d5241
        .word 0
    entry:
        msr daifset, #0xf
        adrp x1, __stack
        add x1, x1, :lo12:__stack
        mov sp, x1
        bl run
    1:  wfe
        b 1b
    .balign 256
    .global __qemu
    __qemu:
        movz x0, #0x8200, lsl #16
        b _start
"#
);

#[unsafe(link_section = ".mailbox")]
static mut OUT: [u64; 12] = [0; 12];

fn finish(mut row: [u64; 12]) -> ! {
    // SAFETY: one test CPU, OUT and the stack occupy disjoint pages
    // inside the fixture image. Publish the ready word last.
    unsafe {
        row[0] = 0;
        let base = &raw mut OUT;
        core::ptr::write_volatile(base, row);
        asm!("dsb sy", options(nostack, preserves_flags));
        core::ptr::write_volatile(base.cast::<u64>(), MAGIC);
        loop {
            asm!("wfe", options(nostack, preserves_flags));
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn run(address: usize) -> ! {
    let mut row = [0u64; 12];
    if address != TREE {
        row[1] = 6;
        finish(row);
    }
    // SAFETY: the harness reserves a fixed two MiB of QEMU RAM at TREE,
    // loads at most that much immutable data there and starts one vCPU.
    let raw = unsafe { core::slice::from_raw_parts(TREE as *const u8, board::MAX_TREE) };
    let Some(size) = board::tree_size(raw) else {
        row[1] = 1;
        finish(row)
    };
    row[11] = size as u64;
    match sdm845::inspect(&raw[..size]) {
        Ok(r) => {
            row[2] = r.ram_bytes.unwrap_or(0);
            row[3] = r.fixed as u64;
            row[4] = r.fixed_bytes;
            row[5] = r.dynamic as u64;
            row[6] = r.dynamic_bytes;
            if let Some(f) = r.framebuffer {
                row[7] = u64::from(f.panel.width);
                row[8] = u64::from(f.panel.height);
                row[9] = u64::from(f.stride);
            }
            row[10] = r.banks as u64;
        }
        Err(e) => {
            row[1] = match e {
                Error::Tree => 1,
                Error::Identity => 2,
                Error::Memory => 3,
                Error::Reservation => 4,
                Error::Framebuffer => 5,
            }
        }
    }
    finish(row)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    let mut row = [0; 12];
    row[1] = 7;
    finish(row)
}
