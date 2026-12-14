//! BSP-local timer upcalls for the single active ring-3 address space.
//! Only the saved user RIP is replaced, so a bad user stack faults in ring 3.
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};

pub(crate) static LAPIC: AtomicU64 = AtomicU64::new(0);
pub(crate) static BEGIN: AtomicU64 = AtomicU64::new(0);
pub(crate) static END: AtomicU64 = AtomicU64::new(0);
pub(crate) static HANDLER: AtomicU64 = AtomicU64::new(0);
pub(crate) static RESUME: AtomicU64 = AtomicU64::new(0);
static VECTOR: AtomicU64 = AtomicU64::new(0);

/// Supplies the BSP's identity-mapped xAPIC registers and installed IRQ vector.
///
/// # Safety
/// The MMIO page must remain mapped in every active address space.
pub unsafe fn configure(base: u64, vector: u8) {
    LAPIC.store(base, Ordering::Relaxed);
    VECTOR.store(vector as u64, Ordering::Relaxed);
}

fn valid_registration(image: Range<u64>, begin: u64, end: u64, handler: u64) -> bool {
    image.contains(&begin)
        && begin < end
        && end <= image.end
        && image.contains(&handler)
        && !(begin..end).contains(&handler)
}

fn write_register(base: u64, offset: u64, value: u32) {
    // SAFETY: configure establishes the lifetime of the BSP MMIO page.
    unsafe { ((base + offset) as *mut u32).write_volatile(value) }
}

/// Sleep until an IRQ or a one-shot deadline, preserving the user timer mode.
///
/// # Safety
/// Only the BSP with IF clear, a configured xAPIC and live IRQ handlers may
/// call this. The caller must close the final readiness race before entry.
pub unsafe fn sleep_irq(ticks: u32) {
    let base = LAPIC.load(Ordering::Relaxed);
    let vector = VECTOR.load(Ordering::Relaxed) as u32;
    let periodic = END.load(Ordering::Acquire) != 0;
    write_register(base, 0x320, vector | if ticks == 0 { 1 << 16 } else { 0 });
    write_register(base, 0x380, ticks);
    // STI blocks delivery until the following HLT has started.
    unsafe { core::arch::asm!("sti", "hlt", "cli", options(nostack)) };
    write_register(base, 0x320, vector | if periodic { 1 << 17 } else { 1 << 16 });
    write_register(base, 0x380, if periodic { 1_000_000 } else { 0 });
}

/// Measure timer decay during boot before user timer registration.
///
/// # Safety
/// Caller owns a configured BSP LAPIC with the timer masked.
pub unsafe fn measure_ticks(delay: impl FnOnce()) -> u32 {
    let base = LAPIC.load(Ordering::Relaxed);
    write_register(base, 0x380, u32::MAX);
    delay();
    let left = unsafe { ((base + 0x390) as *const u32).read_volatile() };
    write_register(base, 0x380, 0);
    u32::MAX - left
}

/// Starts periodic delivery to a validated user entry on this BSP.
/// Registration and teardown run with the application suspended.
pub fn register(image: Range<u64>, begin: u64, end: u64, handler: u64) -> bool {
    let base = LAPIC.load(Ordering::Relaxed);
    if base == 0 || !valid_registration(image, begin, end, handler) {
        return false;
    }
    BEGIN.store(begin, Ordering::Relaxed);
    HANDLER.store(handler, Ordering::Relaxed);
    END.store(end, Ordering::Release);
    write_register(
        base,
        0x320,
        (1 << 17) | VECTOR.load(Ordering::Relaxed) as u32,
    );
    write_register(base, 0x380, 1_000_000);
    true
}

/// Consumes the interrupted instruction pointer from the most recent upcall.
pub fn take_resume_pc() -> u64 {
    RESUME.swap(0, Ordering::Relaxed)
}

/// Disarms the timer and discards all addresses belonging to the old process.
pub fn stop() {
    if END.swap(0, Ordering::AcqRel) != 0 {
        let base = LAPIC.load(Ordering::Relaxed);
        write_register(
            base,
            0x320,
            (1 << 16) | VECTOR.load(Ordering::Relaxed) as u32,
        );
        write_register(base, 0x380, 0);
    }
    RESUME.store(0, Ordering::Relaxed);
}

/// Timer registration saved across a nested child execution.
pub struct Registration {
    pub begin: u64,
    pub end: u64,
    pub handler: u64,
}

/// Stop delivery and return the parent's registration for [`resume`].
/// A nested child must not receive the parent's handler addresses.
pub fn suspend() -> Option<Registration> {
    let end = END.swap(0, Ordering::AcqRel);
    let base = LAPIC.load(Ordering::Relaxed);
    if end != 0 && base != 0 {
        write_register(base, 0x320, (1 << 16) | VECTOR.load(Ordering::Relaxed) as u32);
        write_register(base, 0x380, 0);
    }
    RESUME.store(0, Ordering::Relaxed);
    if end == 0 {
        return None;
    }
    Some(Registration {
        begin: BEGIN.load(Ordering::Relaxed),
        end,
        handler: HANDLER.load(Ordering::Relaxed),
    })
}

/// Re-arm a registration returned by [`suspend`] after the child returned.
pub fn resume(registration: Registration) {
    let base = LAPIC.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    BEGIN.store(registration.begin, Ordering::Relaxed);
    HANDLER.store(registration.handler, Ordering::Relaxed);
    END.store(registration.end, Ordering::Release);
    write_register(base, 0x320, (1 << 17) | VECTOR.load(Ordering::Relaxed) as u32);
    write_register(base, 0x380, 1_000_000);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handler_and_preemptible_instructions_stay_in_user_image() {
        let image = 100..200;
        for (begin, end, handler, valid) in [
            (120, 200, 100, true),
            (100, 150, 150, true),
            (99, 150, 175, false),
            (100, 201, 100, false),
            (120, 120, 110, false),
            (150, 120, 110, false),
            (120, 170, 130, false),
            (120, 170, u64::MAX, false),
        ] {
            assert_eq!(
                valid_registration(image.clone(), begin, end, handler),
                valid
            );
        }
    }
}
