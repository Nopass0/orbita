//! Bare metal EL1 entry for QEMU virt. No firmware services past the loader.
use core::arch::{asm, global_asm};
use core::fmt::{self, Write};
use core::panic::PanicInfo;
use core::ptr::{NonNull, read_volatile, write_volatile};
use orbita_handset::board::{self, Board};
use orbita_mm::KernelAllocator;

global_asm!(
    include_str!("entry.S"),
    include_str!("activity.S"),
    options(raw)
);

#[global_allocator]
static HEAP: KernelAllocator = KernelAllocator::new();

unsafe extern "C" {
    static __stack_top: u8;
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            // SAFETY: Fixed PL011 registers on the only supported machine.
            unsafe {
                while read_volatile((board::UART + 0x18) as *const u32) & 32 != 0 {
                    core::hint::spin_loop();
                }
                write_volatile(board::UART as *mut u32, u32::from(b));
            }
        }
        Ok(())
    }
}

macro_rules! log {
    ($($arg:tt)*) => {{
        use core::fmt::Write as _;
        let _ = writeln!($crate::arch::Serial, $($arg)*);
    }};
}

fn park() -> ! {
    loop {
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn arm_fault(esr: u64, pc: u64, far: u64) -> ! {
    log!("ARM64 fault esr={esr:#x} pc={pc:#x} far={far:#x}");
    park()
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    log!("ARM64 panic {info}");
    park()
}

fn memory(dtb: usize) -> Option<Board> {
    let image = (&raw const __stack_top) as usize;
    let bytes = |n: usize| {
        let end = dtb.checked_add(n)?;
        if dtb < board::RAM
            || dtb & 7 != 0
            || end > board::END
            || (dtb < image && end > board::RAM + 0x80000)
        {
            return None;
        }
        // SAFETY: x0 points to immutable RAM supplied by QEMU's Image loader.
        // Check each extent against the identity map and exclude the kernel.
        Some(unsafe { core::slice::from_raw_parts(dtb as *const u8, n) })
    };
    let size = board::tree_size(bytes(board::HEADER)?)?;
    let board = Board::parse(bytes(size)?)?;
    let heap = board.heap(image, dtb..dtb + size)?;
    log!(
        "virt ram={} MiB slots={} rtc={} heap={} MiB",
        board.ram >> 20,
        board.slots.count_ones(),
        board.clock,
        heap.len() >> 20
    );
    // SAFETY: All other users (FDT, image, tables, stack) are excluded.
    unsafe { HEAP.init(NonNull::new(heap.start as *mut u8)?, heap.len()) }
    Some(board)
}

#[unsafe(no_mangle)]
extern "C" fn arm_main(dtb: usize) -> ! {
    log!("Orbita Phone ARM64 EL1 dtb={dtb:#x}");
    let board = memory(dtb).expect("unsupported boot tree or memory layout");
    activity::init();
    phone::start(board)
}

mod accounts;
mod activity;
mod bus;
mod input;
mod network;
mod phone;
mod preferences;
mod peripherals;
mod channels;
mod screen;
mod fanout;
mod smp;
mod services;
mod sound;
mod storage;
mod time;
