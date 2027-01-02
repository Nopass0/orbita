//! One slot for an offline reopen of the same protected program version.
//! No disk operation or allocator work is performed while holding its lock.
use super::{Desktop, String, monotonic_ms};
use orbita_linux_abi::runtime::{
    console::linked::SourceWindow,
    wayland::{ReadBlocks, RecentProgram},
};
use spin::Mutex;

#[cfg(feature = "desktop-reopen-profile")]
use super::port;

#[cfg(feature = "desktop-reopen-profile")]
struct Removal {
    age: Option<u64>,
    free_mib: usize,
}

struct Slot {
    saved: Option<RecentProgram>,
    #[cfg(feature = "desktop-reopen-profile")]
    removal: Option<Removal>,
}

impl Slot {
    const fn new(saved: Option<RecentProgram>) -> Self {
        Self {
            saved,
            #[cfg(feature = "desktop-reopen-profile")]
            removal: None,
        }
    }
}

static RECENT: Mutex<Slot> = Mutex::new(Slot::new(None));

// The source-desktop comparison exports numbers only. "bound" says a
// reference was handed over. USB counters independently measure actual I/O.
#[cfg(feature = "desktop-reopen-profile")]
fn evidence(network: bool, bytes: usize, matched: bool, bound: bool, free: usize) {
    if let Some(pid) = port(|b| b.owner) {
        orbita_platform::log_record_fmt(format_args!(
            "usb-reopen: pid={pid} network={} bytes={bytes} matched={} bound={} free_mib={}",
            u8::from(network), u8::from(matched), u8::from(bound), free >> 20,
        ));
    }
}

pub(super) fn accepted(bytes: Option<ReadBlocks>, epoch: (usize, u64)) {
    let Some(bytes) = bytes else {
        #[cfg(feature = "desktop-reopen-profile")]
        evidence(true, 0, false, false, crate::ALLOCATOR.stats().free_bytes);
        return;
    };
    let free = crate::ALLOCATOR.stats().free_bytes;
    #[cfg(feature = "desktop-reopen-profile")]
    let size = bytes.retained_bytes();
    let next = bytes.save(epoch, monotonic_ms(), free);
    #[cfg(feature = "desktop-reopen-profile")]
    let bound = next.is_some();
    let previous = core::mem::replace(&mut *RECENT.lock(), Slot::new(next));
    drop(previous);
    #[cfg(feature = "desktop-reopen-profile")]
    evidence(true, size, true, bound, free);
}

pub(super) fn open(
    program: SourceWindow,
    args: &[String],
    epoch: (usize, u64),
) -> Result<Desktop<'static>, String> {
    // The normal per-user path, execution and source checks have already
    // completed. Only an exact immutable handle can consume these bytes.
    let file = program.disk_source();
    let mut slot = RECENT.lock();
    #[cfg(feature = "desktop-reopen-profile")]
    let bytes = slot.saved.as_ref().map_or(0, RecentProgram::retained_bytes);
    #[cfg(feature = "desktop-reopen-profile")]
    let removal = slot.removal.take();
    let candidate = slot.saved.take_if(|saved| file.is_some_and(|f| saved.same_file(f)));
    drop(slot);
    #[cfg(feature = "desktop-reopen-profile")]
    let matched = candidate.is_some();
    let free = crate::ALLOCATOR.stats().free_bytes;
    let desktop = match candidate {
        Some(saved) => saved.open(program, args, epoch, monotonic_ms(), free),
        None => Desktop::open_source(program, args),
    }?;
    #[cfg(feature = "desktop-reopen-profile")]
    evidence(false, bytes, matched, desktop.has_startup_bytes(), free);
    #[cfg(feature = "desktop-reopen-profile")]
    if let Some(record) = removal && let Some(pid) = port(|b| b.owner) {
        orbita_platform::log_record_fmt(format_args!(
            "usb-pruned: pid={pid} age_ms={} reset={} free_mib={}",
            record.age.unwrap_or(0), u8::from(record.age.is_none()), record.free_mib,
        ));
    }
    Ok(desktop)
}

/// Drop stale or excessive retained bytes on the shell's existing collection turn.
pub(crate) fn collect_recent_program() {
    let free = crate::ALLOCATOR.stats().free_bytes;
    let old = {
        let mut slot = RECENT.lock();
        // Sample after acquiring the slot. The accepting CPU could have
        // installed a new program between the heap sample and this lock.
        let now = monotonic_ms();
        let old = slot.saved.take_if(|saved| saved.expired(now, free));
        #[cfg(feature = "desktop-reopen-profile")]
        if let Some(saved) = &old {
            slot.removal = Some(Removal { age: saved.age_ms(now), free_mib: free >> 20 });
        }
        old
    };
    drop(old);
}
