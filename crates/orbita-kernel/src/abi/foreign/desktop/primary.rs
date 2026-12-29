//! A recoverable image miss first stops the BSP's current direct process.
//! Only the stopped owner on the normal kernel stack can read a sector.
use super::*;
use core::ops::Range;
mod gate;
#[cfg(feature = "test-owner-profile")]
mod measure;
#[cfg(feature = "test-owner-profile")]
pub(in crate::abi) use measure::OwnerTiming;

static WINDOW: gate::Window = gate::Window::new();

fn page_owner() -> Option<u64> {
    #[cfg(not(feature = "command-pages"))]
    return library_root();
    #[cfg(feature = "command-pages")]
    {
        let root = stopped()?;
        // Slice::start and the fault trap still read CPUID directly. A
        // stopped entry can verify the boot CPU via its immutable GDTR
        // binding. Refuse an unpublished or foreign table without retry.
        #[cfg(any(feature = "test-page-gdtr", feature = "desktop-owner-gdtr"))]
        let cpu = orbita_arch_x86_64::gdt::current_bsp_apic()?;
        #[cfg(not(any(feature = "test-page-gdtr", feature = "desktop-owner-gdtr")))]
        let cpu = smp_ap::apic_id();
        if cpu != BSP.load(Ordering::Acquire) || FIXED.load(Ordering::Relaxed)
            || syscall::switch_pending()
        {
            return None;
        }
        #[cfg(feature = "test-compact-owner")]
        let valid = scheduler::owns_page_context(root, COMMAND_OWNER.load(Ordering::Acquire));
        #[cfg(not(feature = "test-compact-owner"))]
        let valid = (scheduler::direct_context(root) || COMMAND_OWNER.load(Ordering::Acquire) == root)
            && scheduler::owns_context(root);
        valid.then_some(root)
    }
}

#[cfg(any(feature = "test-demand-stack", feature = "test-source-owner-gdtr"))]
pub(super) fn stack_owner() -> bool {
    !cfg!(feature = "parallel-quantum") && page_owner().is_some()
}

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
    STOP_TICK.store(timestamp(), Ordering::Relaxed);
    REASON.store(reason, Ordering::Relaxed);
    true
}

pub(super) fn enter(
    regs: &mut abi::Registers,
    mut labels: Option<abi::linux::Linux>,
    span: kernel::FaultRanges,
    resolve: &mut dyn FnMut(u64, u64) -> kernel::PrimaryFault,
) -> Option<kernel::Entry> {
    #[cfg(feature = "test-demand-stack")]
    let (image, stack) = (span.image.as_ref(), span.stack.as_ref());
    #[cfg(not(feature = "test-demand-stack"))]
    let (image, stack) = (Some(&span), None);
    let invalid = |r: &Range<u64>| r.start < sparse::BASE || r.end > sparse::END;
    if cfg!(feature = "parallel-quantum") || image.is_some_and(invalid) || stack.is_some_and(invalid) {
        return None;
    }
    #[cfg(feature = "test-owner-profile")]
    let mut timing = measure::Entry::start();
    #[cfg(feature = "test-owner-profile")]
    let mut page_owner = || timing.owner.measure(page_owner);
    #[cfg(feature = "test-owner-profile")]
    let mut resolve = |address, error| timing.resolve.measure(|| resolve(address, error));

    // No callback or interruptible work separates this check from the
    // very first validation below. Only this one duplicate can be omitted.
    let mut owner = gate::CheckedRoot::begin(|| page_owner())?;
    let mut completed = kernel::LocalReplies::default();
    let mut cpu = kernel::CpuTime::default();
    loop {
        // Consume the first-entry marker before arming. Every timer and
        // syscall returns through the post-check. A retry after resolve()
        // checks the active CPU, root and scheduler again before any arm.
        let root = owner.before_arm(|| page_owner())?;
        if !validated(root, regs) || !WINDOW.arm_regions(root, image, stack) {
            return None;
        }
        let result = run_frame(root, regs, labels);
        // Close the gate even on kill or an invalid captured frame.
        let address = WINDOW.disarm();
        let (reason, count, part) = result?;
        cpu.add(part);
        if !owner.matches(page_owner()) {
            return None;
        }
        completed = completed.checked_add(count)?;
        if LocalCalls::count(completed) != 0 {
            // A fault must not renew the per-entry local reply budget.
            labels = None;
        }
        if let Some(stop) = stopped_reason(reason) {
            return (address == 0).then_some((stop, completed, cpu));
        }
        let error = gate::fault_in(reason, address, image, stack, regs.rip)?;
        if !regs.sanitize()
            || !(sparse::BASE..=sparse::END).contains(&regs.rsp)
            || ((error != 20 || regs.rip >> 12 != address >> 12)
                && !sparse::executable(&CloneFrames::new(), root, regs.rip))
        {
            return None;
        }
        match resolve(address, error) {
            kernel::PrimaryFault::Resolved => {}
            kernel::PrimaryFault::Denied if owner.matches(page_owner()) => {
                // Never replay the denied instruction or dispatch its registers.
                #[cfg(feature = "desktop-usb-outcome")]
                let completed = completed.with_page_denial(error);
                return Some((Stop::UserFault, completed, cpu));
            }
            kernel::PrimaryFault::Denied | kernel::PrimaryFault::Failed => return None,
        }
        // Revalidate the selected root and actual executable PTE before retry.
    }
}
