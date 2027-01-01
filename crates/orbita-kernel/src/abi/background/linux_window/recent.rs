//! One slot for an offline reopen of the same protected program version.
//! No disk operation or allocator work is performed while holding its lock.
use super::{Desktop, String, monotonic_ms};
use orbita_linux_abi::runtime::{
    console::linked::SourceWindow,
    wayland::{ReadBlocks, RecentProgram},
};
use spin::Mutex;

static RECENT: Mutex<Option<RecentProgram>> = Mutex::new(None);

pub(super) fn accepted(bytes: ReadBlocks, epoch: (usize, u64)) {
    let free = crate::ALLOCATOR.stats().free_bytes;
    let next = bytes.save(epoch, monotonic_ms(), free);
    let previous = core::mem::replace(&mut *RECENT.lock(), next);
    drop(previous);
}

pub(super) fn open(
    program: SourceWindow,
    args: &[String],
    epoch: (usize, u64),
) -> Result<Desktop<'static>, String> {
    // The normal per-user path, execution and source checks have already
    // completed. Only an exact immutable handle can consume these bytes.
    let candidate = program.disk_source().and_then(|file| {
        let mut slot = RECENT.lock();
        if slot.as_ref()?.same_file(file) {
            slot.take()
        } else {
            None
        }
    });
    match candidate {
        Some(saved) => saved.open(
            program,
            args,
            epoch,
            monotonic_ms(),
            crate::ALLOCATOR.stats().free_bytes,
        ),
        None => Desktop::open_source(program, args),
    }
}

/// Drop stale or excessive retained bytes on the shell's existing collection turn.
pub(crate) fn collect_recent_program() {
    let now = monotonic_ms();
    let free = crate::ALLOCATOR.stats().free_bytes;
    let old = RECENT.lock().take_if(|saved| saved.expired(now, free));
    drop(old);
}
