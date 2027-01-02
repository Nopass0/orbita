//! Eligibility for the short-lived foreground console root.
//! Accept only a validated program and the launcher's actual credentials.
//! The caller separately checks the origin, the stopped BSP and the scheduler.
use orbita_abi::context;
use orbita_compat::{
    Platform,
    native::{self, Program},
};
use orbita_process::startup::Startup;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Fixed,
    Sparse,
}

fn ordinary(start: &Startup) -> bool {
    let id = start.uid;
    start.pid != 0
        && !matches!(id, 0 | u32::MAX)
        && [
            start.real_uid,
            start.saved_uid,
            start.gid,
            start.real_gid,
            start.saved_gid,
        ]
        .into_iter()
        .all(|value| value == id)
        && (start.capabilities
            | start.effective_capabilities
            | start.inheritable_capabilities
            | start.bounding_capabilities
            | start.ambient_capabilities)
            == 0
}

pub(super) fn select(program: &Program<'_>, start: &Startup) -> Option<Layout> {
    if !ordinary(start)
        || program.platform() != Platform::Linux
        || program.ia32()
        || !program.imports().is_empty()
        || program.stack_base() != native::STACK_BASE
    {
        return None;
    }
    // Never mix high and low images or allow the SDK and stack intervals.
    // Bound the entire image including zero-fill, independent of file length.
    let entry = program.entry();
    let (layout, lower, upper) = if (native::LOW..native::END).contains(&entry) {
        (Layout::Fixed, native::LOW, native::END)
    } else {
        (Layout::Sparse, native::BASE, context::HIGH)
    };
    checked_image(program, layout, lower, upper)
}

/// Win64 commands use their own high image interval, never the Linux
/// fixed mapping. Exclude TLS, GUI callbacks and the low IA32 lease.
pub(super) fn select_windows(program: &Program<'_>, start: &Startup) -> Option<Layout> {
    if !ordinary(start)
        || start.uid < 1000
        || program.platform() != Platform::Windows
        || program.ia32()
        || program.thread_environment().is_some()
        || program.stack_base() != native::STACK_BASE
        || program.gate_base() != native::GATES
        || program.imports().is_empty()
        || program.imports().iter().any(|call| call.interactive())
        // Include dynamic process-local exports when bounding the gate page.
        || program.gate_return(native::PAGE / native::STRIDE).is_some()
    {
        return None;
    }
    checked_image(program, Layout::Sparse, native::BASE, native::GATES)
}

fn checked_image(
    program: &Program<'_>,
    layout: Layout,
    mut lower: u64,
    upper: u64,
) -> Option<Layout> {
    let entry = program.entry();
    let mut remaining = orbita_compat::MAX_IMAGE as u64;
    let mut executable = false;
    for region in program.regions() {
        let (addr, len) = (region.address(), region.length());
        let end = addr.checked_add(len)?;
        remaining = remaining.checked_sub(len)?;
        let (offset, bytes) = region.initial();
        let data = addr.checked_add(offset)?;
        let initialized = data.checked_add(bytes.len() as u64)?;
        if addr < lower
            || len == 0
            || (addr | len) % native::PAGE != 0
            || end > upper
            || initialized > end
            || !matches!(region.rights(), 1 | 3 | 5)
            || (addr < native::STACK_BASE + native::STACK_SIZE && native::STACK_BASE < end)
        {
            return None;
        }
        executable |= region.rights() == 5 && (data..initialized).contains(&entry);
        lower = end;
    }
    executable.then_some(layout)
}
