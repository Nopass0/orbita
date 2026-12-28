//! BSP-local process quanta and per-process timer upcalls.
//! Only the saved user RIP is replaced, so a bad user stack faults in ring 3.
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};

/// Whether a BSP process quantum can interrupt a user program.
pub fn available() -> bool {
    LAPIC.load(Ordering::Acquire) != 0 && VECTOR.load(Ordering::Relaxed) != 0
}

const QUANTUM_TICKS: u32 = 1_000_000;

pub(crate) static LAPIC: AtomicU64 = AtomicU64::new(0);
pub(crate) static BEGIN: AtomicU64 = AtomicU64::new(0);
pub(crate) static END: AtomicU64 = AtomicU64::new(0);
pub(crate) static HANDLER: AtomicU64 = AtomicU64::new(0);
pub(crate) static RESUME: AtomicU64 = AtomicU64::new(0);
pub(crate) static TICK: AtomicU64 = AtomicU64::new(0);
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
    let periodic = periodic();
    write_register(base, 0x320, vector | if ticks == 0 { 1 << 16 } else { 0 });
    write_register(base, 0x380, ticks);
    // STI blocks delivery until the following HLT has started.
    unsafe { core::arch::asm!("sti", "hlt", "cli", options(nostack)) };
    write_register(base, 0x320, vector | if periodic { 1 << 17 } else { 1 << 16 });
    write_register(base, 0x380, if periodic { QUANTUM_TICKS } else { 0 });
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

/// Only the desktop scheduler may own the BSP timer across a peer join.
/// Never borrow the counter while a user upcall shares its tick.
#[cfg(feature = "parallel-quantum")]
pub fn can_join_peer() -> bool {
    available() && TICK.load(Ordering::Acquire) != 0 && END.load(Ordering::Acquire) == 0
}

/// Wait for an admitted AP without charging its remaining one-shot time
/// to the next BSP user entry. A ready result needs no LAPIC writes.
///
/// # Safety
/// The BSP must have checked [`can_join_peer`], stopped its user thread and
/// masked interrupts. The closure only collects this AP's result. It must
/// not run user code, modify timer state, enable interrupts or unwind.
#[cfg(feature = "parallel-quantum")]
pub unsafe fn join_peer<T>(collect: impl FnMut() -> Option<T>) -> T {
    let base = LAPIC.load(Ordering::Relaxed);
    collect_paused(collect, |ticks| write_register(base, 0x380, ticks))
}

#[cfg(feature = "parallel-quantum")]
fn collect_paused<T>(
    mut collect: impl FnMut() -> Option<T>,
    mut count: impl FnMut(u32),
) -> T {
    if let Some(result) = collect() {
        return result;
    }
    // Writing zero to the initial count stops the local periodic timer.
    // The vector, scheduler callback, pending IRQs and AP timer are intact.
    count(0);
    let result = loop {
        if let Some(result) = collect() {
            break result;
        }
        core::hint::spin_loop();
    };
    count(QUANTUM_TICKS);
    result
}

/// Starts periodic delivery to a validated user entry on this BSP.
/// Registration and teardown run with the application suspended.
pub fn register(image: Range<u64>, begin: u64, end: u64, handler: u64) -> bool {
    let base = LAPIC.load(Ordering::Relaxed);
    if base == 0 || !valid_registration(image, begin, end, handler) {
        return false;
    }
    let was = periodic();
    BEGIN.store(begin, Ordering::Relaxed);
    HANDLER.store(handler, Ordering::Relaxed);
    END.store(end, Ordering::Release);
    if !was {
        arm(true);
    }
    true
}

fn periodic() -> bool {
    END.load(Ordering::Acquire) != 0 || TICK.load(Ordering::Relaxed) != 0
}

fn arm(enabled: bool) {
    #[cfg(test)]
    if !enabled {
        tests::DISARMS.fetch_add(1, Ordering::Relaxed);
    }
    let base = LAPIC.load(Ordering::Relaxed);
    if base != 0 {
        let mode = if enabled { 1 << 17 } else { 1 << 16 };
        write_register(base, 0x320, mode | VECTOR.load(Ordering::Relaxed) as u32);
        write_register(base, 0x380, if enabled { QUANTUM_TICKS } else { 0 });
    }
}

/// Install the BSP process tick, sharing the periodic timer with user upcalls.
///
/// # Safety
/// Call with interrupts masked on the BSP. The callback must return with
/// interrupts masked and may only request a switch to a valid ring-3 frame.
pub unsafe fn set_tick(callback: Option<extern "win64" fn()>) {
    let was = periodic();
    TICK.store(callback.map_or(0, |f| f as usize as u64), Ordering::Release);
    if was != periodic() {
        arm(!was);
    }
}

/// Consumes the interrupted instruction pointer from the most recent upcall.
pub fn take_resume_pc() -> u64 {
    RESUME.swap(0, Ordering::Relaxed)
}

/// Disarm both consumers when leaving the root address space.
pub fn stop() {
    TICK.store(0, Ordering::Release);
    END.store(0, Ordering::Release);
    RESUME.store(0, Ordering::Relaxed);
    arm(false);
}

/// Per-process upcall state, including a pending return from the handler.
#[derive(Clone, Copy)]
pub struct Registration {
    begin: u64,
    end: u64,
    handler: u64,
    resume: u64,
}

impl Registration {
    /// Mirror the timer entry stub for a frame stopped on another processor.
    /// Only one upcall may own the original program counter at a time.
    pub fn interrupt(&mut self, rip: &mut u64) {
        if self.resume == 0 && (self.begin..self.end).contains(rip) {
            self.resume = *rip;
            *rip = self.handler;
        }
    }
}

/// Capture the current process's registration while ring 3 is suspended.
pub fn snapshot() -> Option<Registration> {
    let end = END.load(Ordering::Acquire);
    (end != 0).then(|| Registration {
        begin: BEGIN.load(Ordering::Relaxed),
        end,
        handler: HANDLER.load(Ordering::Relaxed),
        resume: RESUME.load(Ordering::Relaxed),
    })
}

/// Save the current upcall and disarm both timer consumers together.
/// Use on the BSP with interrupts masked after a desktop quantum. The
/// scheduler installs its own tick when resuming the saved registration.
pub fn park() -> Option<Registration> {
    let saved = snapshot();
    stop();
    saved
}

/// Replace user addresses without restarting an active process quantum.
pub fn restore(registration: Option<Registration>) {
    let was = periodic();
    if let Some(reg) = registration {
        BEGIN.store(reg.begin, Ordering::Relaxed);
        HANDLER.store(reg.handler, Ordering::Relaxed);
        RESUME.store(reg.resume, Ordering::Relaxed);
        END.store(reg.end, Ordering::Release);
    } else {
        END.store(0, Ordering::Release);
        RESUME.store(0, Ordering::Relaxed);
    }
    if was != periodic() {
        arm(!was);
    }
}

/// Save the parent's upcall across synchronous child execution.
pub fn suspend() -> Option<Registration> {
    let saved = snapshot();
    restore(None);
    saved
}

/// Restore the registration saved by [`suspend`].
pub fn resume(registration: Registration) {
    restore(Some(registration));
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only tests touching the BSP timer state need serialization.
    static TIMER: spin::Mutex<()> = spin::Mutex::new(());
    pub(super) static DISARMS: AtomicU64 = AtomicU64::new(0);

    #[cfg(feature = "parallel-quantum")]
    #[test]
    fn ready_peer_never_delays_the_next_tick() {
        let result = collect_paused(|| Some(42), |_| panic!("unexpected LAPIC write"));
        assert_eq!(result, 42);
    }

    #[cfg(feature = "parallel-quantum")]
    #[test]
    fn late_peer_does_not_spend_the_next_bsp_quantum() {
        use core::cell::Cell;
        for reply in [Ok(7), Err("fault")] {
            let mut polls = 0;
            let initial = Cell::new(QUANTUM_TICKS);
            let mut writes = [u32::MAX; 2];
            let mut index = 0;
            let result = collect_paused(
                || {
                    polls += 1;
                    if polls == 1 {
                        assert_eq!(initial.get(), QUANTUM_TICKS);
                    } else {
                        // Each wait here can exceed a full period. An armed
                        // periodic counter would deliver a stale IRQ at iret.
                        assert_eq!(initial.get(), 0);
                    }
                    (polls == 8).then_some(reply)
                },
                |ticks| {
                    writes[index] = ticks;
                    index += 1;
                    initial.set(ticks);
                },
            );
            assert_eq!(result, reply);
            assert_eq!(writes, [0, QUANTUM_TICKS]);
            assert_eq!(initial.get(), QUANTUM_TICKS);
        }
    }

    #[test]
    fn remote_timer_preserves_the_first_interrupted_user_pc() {
        let mut timer = Registration { begin: 100, end: 150, handler: 170, resume: 0 };
        let mut outside = 150;
        timer.interrupt(&mut outside);
        assert_eq!(outside, 150);
        let mut pc = 100;
        timer.interrupt(&mut pc);
        assert_eq!(pc, 170);
        let mut nested = 120;
        timer.interrupt(&mut nested);
        assert_eq!((nested, timer.resume), (120, 100));
    }
    #[test]
    fn switching_preserves_pending_upcall_only_for_its_owner() {
        let _timer = TIMER.lock();
        // No MMIO configured on the host.
        restore(Some(Registration {
            begin: 100,
            end: 150,
            handler: 170,
            resume: 123,
        }));
        let parent = suspend();
        assert!(snapshot().is_none());
        assert_eq!(take_resume_pc(), 0);
        restore(parent);
        assert_eq!(snapshot().unwrap().handler, 170);
        assert_eq!(take_resume_pc(), 123);
        assert_eq!(take_resume_pc(), 0);
        stop();
        assert!(!periodic());
    }

    #[test]
    fn parking_disarms_once_and_preserves_only_the_owner_upcall() {
        let _timer = TIMER.lock();
        for upcall in [false, true] {
            // Stand in for a scheduler tick. No IRQ stub or MMIO on the host.
            TICK.store(1, Ordering::Release);
            restore(upcall.then_some(Registration {
                begin: 100,
                end: 150,
                handler: 170,
                resume: 123,
            }));
            DISARMS.store(0, Ordering::Relaxed);
            let saved = park();
            assert_eq!(DISARMS.load(Ordering::Relaxed), 1);
            assert!(!periodic());
            assert!(snapshot().is_none());
            assert_eq!(take_resume_pc(), 0);
            assert_eq!(saved.is_some(), upcall);
            restore(saved);
            assert_eq!(take_resume_pc(), if upcall { 123 } else { 0 });
            stop();
        }
    }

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
