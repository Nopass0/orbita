//! One slot for an offline reopen of the same protected program version.
//! No disk operation or allocator work is performed while holding its lock.
use super::{Desktop, String, monotonic_ms, port};
use orbita_linux_abi::runtime::{
    console::linked::SourceWindow,
    wayland::{ReadBlocks, RecentProgram},
};
use spin::Mutex;

static RECENT: Mutex<Option<RecentProgram>> = Mutex::new(None);

// The source-desktop comparison exports numbers only. "bound" says a
// reference was handed over. USB counters independently measure actual I/O.
fn evidence(network: bool, bytes: usize, matched: bool, bound: bool, free: usize) {
    if let Some(pid) = port(|b| b.owner) {
        orbita_platform::log_record_fmt(format_args!(
            "usb-reopen: pid={pid} network={} bytes={bytes} matched={} bound={} free_mib={}",
            u8::from(network), u8::from(matched), u8::from(bound), free >> 20,
        ));
    }
}

pub(super) fn accepted(bytes: Option<ReadBlocks>, epoch: (usize, u64)) {
    let free = crate::ALLOCATOR.stats().free_bytes;
    let Some(bytes) = bytes else {
        evidence(true, 0, false, false, free);
        return;
    };
    let size = bytes.retained_bytes();
    let next = bytes.save(epoch, monotonic_ms(), free);
    let bound = next.is_some();
    let previous = core::mem::replace(&mut *RECENT.lock(), next);
    drop(previous);
    evidence(true, size, true, bound, free);
}

pub(super) fn open(
    program: SourceWindow,
    args: &[String],
    epoch: (usize, u64),
) -> Result<Desktop<'static>, String> {
    // The normal per-user path, execution and source checks have already
    // completed. Only an exact immutable handle can consume these bytes.
    let mut bytes = 0;
    let candidate = program.disk_source().and_then(|file| {
        let mut slot = RECENT.lock();
        bytes = slot.as_ref()?.retained_bytes();
        if slot.as_ref()?.same_file(file) {
            slot.take()
        } else {
            None
        }
    });
    let matched = candidate.is_some();
    let free = crate::ALLOCATOR.stats().free_bytes;
    let desktop = match candidate {
        Some(saved) => saved.open(program, args, epoch, monotonic_ms(), free),
        None => Desktop::open_source(program, args),
    }?;
    evidence(false, bytes, matched, desktop.has_startup_bytes(), free);
    Ok(desktop)
}

/// Drop stale or excessive retained bytes on the shell's existing collection turn.
pub(crate) fn collect_recent_program() {
    let now = monotonic_ms();
    let free = crate::ALLOCATOR.stats().free_bytes;
    let old = RECENT.lock().take_if(|saved| saved.expired(now, free));
    drop(old);
}
