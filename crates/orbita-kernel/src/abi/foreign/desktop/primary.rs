//! A recoverable image miss first stops the BSP's current direct process.
//! Only the stopped owner on the normal kernel stack can read a sector.
use super::*;
use core::ops::Range;
mod gate;

static WINDOW: gate::Window = gate::Window::new();

// #PF runs with interrupts masked. Never acquire locks, enable interrupts,
// access process bytes, or call a device driver from this function.
pub(super) extern "win64" fn capture(address: u64, error: u64) -> bool {
    if !RUNNING.load(Ordering::Relaxed)
        || FIXED.load(Ordering::Relaxed)
        || smp_ap::apic_id() != BSP.load(Ordering::Acquire)
        || !syscall::ring3_active()
        || syscall::switch_pending()
    {
        return false;
    }
    let Some(reason) = WINDOW.capture(
        OWNER.load(Ordering::Relaxed),
        cpu::read_cr3(),
        address,
        error,
    ) else {
        return false;
    };
    REASON.store(reason, Ordering::Relaxed);
    true
}

pub(super) fn enter(
    regs: &mut abi::Registers,
    mut labels: Option<abi::linux::Linux>,
    span: Range<u64>,
    resolve: &mut dyn FnMut(u64, u64) -> kernel::PrimaryFault,
) -> Option<(Stop, u16)> {
    if cfg!(feature = "parallel-quantum") || span.start < sparse::BASE || span.end > sparse::END {
        return None;
    }
    let root = library_root()?;
    let mut completed = 0u16;
    loop {
        if library_root()? != root || !validated(root, regs) || !WINDOW.arm(root, &span) {
            return None;
        }
        let result = run_frame(root, regs, labels);
        // Close the gate even on kill or an invalid captured frame.
        let address = WINDOW.disarm();
        let (reason, count) = result?;
        if library_root()? != root {
            return None;
        }
        completed = completed.checked_add(count)?;
        if completed != 0 {
            // A fault must not renew the per-entry local reply budget.
            labels = None;
        }
        if let Some(stop) = stopped_reason(reason) {
            return (address == 0).then_some((stop, completed));
        }
        let error = gate::fault(reason, address, &span, regs.rip)?;
        if !regs.sanitize()
            || !(sparse::BASE..=sparse::END).contains(&regs.rsp)
            || ((error == 4 || regs.rip >> 12 != address >> 12)
                && !sparse::executable(&CloneFrames::new(), root, regs.rip))
        {
            return None;
        }
        match resolve(address, error) {
            kernel::PrimaryFault::Resolved => {}
            kernel::PrimaryFault::Denied if library_root() == Some(root) => {
                // Never replay the denied instruction or dispatch its registers.
                return Some((Stop::UserFault, completed));
            }
            kernel::PrimaryFault::Denied | kernel::PrimaryFault::Failed => return None,
        }
        // Revalidate the selected root and actual executable PTE before retry.
    }
}
