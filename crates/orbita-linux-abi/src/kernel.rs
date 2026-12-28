//! Kernel services for the standalone Linux ABI. Registered once at boot.
//! Entry and mapping functions must check that the caller owns the current
//! stopped user root. No buffers can be kept across a call to `enter`.
use alloc::string::String;
use orbita_abi::context::{Registers, linux::Linux};
use spin::Once;

mod local;
pub use local::LocalCalls;
pub mod tcp;

/// Why the isolated ring-3 process returned to the scheduler.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// Registers contain a Linux SYSCALL.
    Syscall,
    /// The process exhausted its current quantum.
    Timer,
}

/// Optional sound connection. All callbacks operate on the current job.
pub struct Sound {
    /// Queued sample frames. None means playback is unavailable.
    pub pending: fn() -> Option<usize>,
    /// Submit mono signed PCM at a validated rate.
    pub send: fn(&[i16], u32) -> bool,
    /// Discard this stream's remaining frames.
    pub clear: fn(),
}

/// Optional, bounded plain-text notifications for the current job.
pub struct Notices {
    /// Replace an owned identifier or post a new item.
    pub post: fn(u32, &str, &str) -> Result<u32, i64>,
    /// Dismiss an owned item.
    pub close: fn(u32) -> Result<(), i64>,
}

/// Populate a vacant mapping within a stopped process family.
/// Only the kernel loader can request this operation.
pub enum ProgramMapping {
    /// Inherit pages at the same address in a new child.
    Fork {
        /// Child's parked slot.
        slot: u32,
        /// Virtual address in both images.
        at: u64,
    },
    /// Allocate fresh private pages in the child, without borrowing
    /// or reading any of the parent's bytes.
    ZeroFork {
        /// Child's parked slot.
        slot: u32,
        /// Virtual address in the child's sparse range.
        at: u64,
    },
    /// Load pages of the same file into a fresh, possibly relocated image.
    Exec {
        /// Existing parked slot holding the previous or sibling image.
        slot: u32,
        /// Virtual address of the immutable source.
        source: u64,
        /// Vacant address in the active root.
        target: u64,
    },
}

/// System-owned operations. Callbacks take kernel buffers and untrusted
/// integer addresses. The platform rechecks the full address range.
pub struct Services {
    /// Resume the current job, restoring the host on every stop.
    /// The count includes only completed same-root calls before this stop.
    pub enter: fn(&mut Registers, Option<Linux>) -> Option<(Stop, u16)>,
    /// Bounded operation from the Orbita user-page ABI.
    pub pages: fn(u64, u64, u64, u64) -> bool,
    /// Commit one sparse image extent with its final rights. Copy the
    /// borrowed kernel bytes during this call and zero-fill the remainder.
    pub commit_image: fn(u64, u64, u32, &[u8]) -> bool,
    /// Map immutable image pages with matching rights or fresh zeroed private leaves.
    pub map_program: fn(ProgramMapping, u64, u32) -> bool,
    /// Copy from a readable guest interval.
    pub read: fn(u64, &mut [u8]) -> bool,
    /// Store into a writable guest interval.
    pub write: fn(u64, &[u8]) -> bool,
    /// Clear a writable guest interval.
    pub clear: fn(u64, usize) -> bool,
    /// Monotonic time since boot in milliseconds.
    pub now_ms: fn() -> u64,
    /// Wall time in milliseconds since 1970 if available.
    pub wall_ms: fn() -> Option<u64>,
    /// Fill the entire buffer using the system entropy source.
    pub random: fn(&mut [u8]) -> bool,
    /// The OS memory inventory as returned by OS_INFO.
    pub memory_info: fn() -> String,
    /// Total bytes in the RAM pool backing file data.
    pub heap_bytes: usize,
    /// Currently available bytes in that same pool.
    pub free_heap: fn() -> usize,
    /// Optional per-job audio channel.
    pub sound: Option<Sound>,
    /// Optional per-job notification channel.
    pub notices: Option<Notices>,
}

static SERVICES: Once<Services> = Once::new();

/// Install the kernel interface exactly once. Returns false on repeat
/// registration and leaves the original callbacks intact.
pub fn install(operations: Services) -> bool {
    let mut installed = false;
    SERVICES.call_once(|| {
        installed = true;
        operations
    });
    installed
}

pub(crate) fn services() -> Option<&'static Services> {
    SERVICES.get()
}

pub(crate) mod media {
    use super::{Sound, services};
    fn stream() -> Option<&'static Sound> {
        services()?.sound.as_ref()
    }
    pub fn browser_audio_pending() -> Option<usize> {
        (stream()?.pending)()
    }
    pub fn audio(samples: &[i16], rate: u32) -> bool {
        stream().is_some_and(|s| (s.send)(samples, rate))
    }
    pub fn audio_clear() {
        if let Some(s) = stream() {
            (s.clear)();
        }
    }
}

pub(crate) mod notification {
    fn center() -> Result<&'static super::Notices, i64> {
        super::services()
            .and_then(|s| s.notices.as_ref())
            .ok_or(-13)
    }
    pub fn post(replaces: u32, title: &str, text: &str) -> Result<u32, i64> {
        (center()?.post)(replaces, title, text)
    }
    pub fn close(id: u32) -> Result<(), i64> {
        (center()?.close)(id)
    }
}
