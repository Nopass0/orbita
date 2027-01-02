//! QEMU virt GICv2 / PSCI 0.2. Only the primary CPU owns the devices.
//! A masked SGI wakes an idle secondary without interrupting a raster job.
use super::{
    fanout::Team,
    time::{Clock, ticks},
};
use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
    sync::atomic::{
        AtomicU8,
        Ordering::{Acquire, Release},
    },
};
use orbita_handset::board::{Board, GICC, GICD};
use orbita_ui::gfx::soft::RasterScratch;

static TEAM: Team<RasterScratch> = Team::new();
static ONLINE: AtomicU8 = AtomicU8::new(0);

/// The boot CPU is always present. Count only secondary CPUs which
/// acknowledged their startup, including a late acknowledgement.
pub(super) fn online_cores() -> u32 {
    1 + ONLINE.load(Acquire).count_ones()
}

unsafe extern "C" {
    fn secondary_entry();
}

pub(super) struct Pool {
    mask: u8,
    reported: bool,
}

impl Pool {
    pub(super) fn start(board: Board, timer: &Clock) -> Self {
        let mut mask = 0;
        for id in 1..=3 {
            let bit = 1u8 << id;
            if board.secondaries & bit == 0 {
                continue;
            }
            let result: u64;
            // SAFETY: FDT validated GIC bases, affinity, PSCI version, HVC
            // conduit and function ID. The entry has a private guarded stack.
            unsafe {
                asm!(
                    "dsb sy",
                    "hvc #0",
                    inlateout("x0") 0xc400_0003u64 => result,
                    in("x1") id as u64,
                    in("x2") secondary_entry as *const () as usize,
                    in("x3") id as u64,
                    clobber_abi("C"),
                    options(nostack)
                );
            }
            if result != 0 {
                log!("ARM64 CPU{id} start failed {}", result as i32);
                continue;
            }
            let end = ticks() + timer.hz * 2;
            while ONLINE.load(Acquire) & bit == 0 && ticks() < end {
                timer.idle(ticks() + timer.hz / 4000);
            }
            mask |= ONLINE.load(Acquire) & bit;
        }
        let pool = Self {
            mask,
            reported: false,
        };
        log!("ARM64 CPUs online={}", pool.count());
        pool
    }

    pub(super) fn count(&self) -> u32 {
        self.mask.count_ones() + 1
    }

    pub(super) fn run(
        &mut self,
        work: &(dyn Fn(&mut RasterScratch) -> bool + Sync),
        scratch: &mut RasterScratch,
        timer: &Clock,
        mut service: impl FnMut(),
    ) {
        let count = TEAM.dispatch(
            self.mask,
            work,
            scratch,
            |mask| {
                // SAFETY: SGI #1, targeted only to processors which booted and
                // acknowledged their banked GICC. Publish before the doorbell.
                unsafe {
                    asm!("dsb sy", options(nostack));
                    write_volatile((GICD + 0xf00) as *mut u32, (u32::from(mask) << 16) | 1);
                    asm!("dsb sy", "isb", options(nostack));
                }
            },
            |waiting| {
                service();
                if waiting {
                    timer.idle(ticks() + timer.hz / 4000);
                }
            },
        );
        if count > 0 && !self.reported {
            self.reported = true;
            log!(
                "ARM64 raster helpers={} strips={count}",
                self.mask.count_ones()
            );
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn arm_worker(id: usize) -> ! {
    let mut scratch = RasterScratch::default();
    // SAFETY: PSCI calls secondary_entry only with a valid GICv2 mapping.
    // These registers are banked per processor, DAIF.I remains set.
    unsafe {
        write_volatile((GICC + 4) as *mut u32, 0xff);
        write_volatile(GICC as *mut u32, 1);
        asm!("dsb sy", "isb", options(nostack));
    }
    ONLINE.fetch_or(1 << id, Release);
    loop {
        if TEAM.accept(id, &mut scratch) {
            continue;
        }
        // SAFETY: A pending SGI between the state check and WFI also wakes
        // this CPU. Acknowledge with the full source ID, ignore spurious IRQs.
        unsafe {
            asm!("dsb sy", "wfi", options(nostack));
            let iar = read_volatile((GICC + 0x0c) as *const u32);
            if iar & 1023 < 1020 {
                write_volatile((GICC + 0x10) as *mut u32, iar);
                asm!("dsb sy", "isb", options(nostack));
            }
        }
    }
}
