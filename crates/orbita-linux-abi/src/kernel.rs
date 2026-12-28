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
    /// The CPU killed this user context. Registers are stale and must never
    /// be dispatched, enqueued or resumed, even when the parent survives.
    UserFault,
}

/// Independently validated windows. The gap is never eligible, and an
/// image write cannot be handled as demand allocation for a stack.
#[cfg(all(feature = "demand-stack", not(target_os = "orbita")))]
pub struct FaultRanges {
    /// Non-present reads and instruction fetches in the immutable image.
    pub image: Option<core::ops::Range<u64>>,
    /// Non-present reads and writes in the private, non-executable stack.
    pub stack: Option<core::ops::Range<u64>>,
}

/// An ordinary image-only demand build uses the original single range.
#[cfg(all(feature = "demand-primary", not(any(feature = "demand-stack", target_os = "orbita"))))]
pub type FaultRanges = core::ops::Range<u64>;

/// Result of one captured, non-present user access.
#[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimaryFault {
    /// The requested page was installed with its final rights.
    Resolved,
    /// The active process has no mapping or lacks the requested rights.
    Denied,
    /// Invalid state, failed I/O, bad digest or a failed publication.
    /// Abort the invocation without retrying or signaling just one process.
    Failed,
}

/// Result of a synchronous two-thread turn in one stopped, private address space.
/// Only an unavailable turn permits retrying the original register images.
#[cfg(feature = "parallel-quantum")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairResult {
    /// Neither frame ran and neither register image was changed.
    Unavailable,
    /// Both CPUs returned to kernel mode before either request was serviced.
    Completed {
        /// The bootstrap processor's stop.
        current: Stop,
        /// Local calls completed on the bootstrap processor.
        local: u16,
        /// The second processor's stop.
        peer: Stop,
        /// The measured entry intervals overlapped on distinct processors.
        overlap: bool,
    },
    /// A frame may have run. Discard the session and never replay it.
    Failed,
}

/// Entry with a stable logical CPU ID, including single-threaded turns.
#[cfg(feature = "parallel-quantum")]
pub type EnterOn = fn(&mut Registers, Option<Linux>, u32) -> Option<(Stop, u16)>;

/// Enter the bootstrap and peer threads and return only after both have stopped.
#[cfg(feature = "parallel-quantum")]
pub type EnterPair = fn(&mut Registers, Option<Linux>, &mut Registers) -> PairResult;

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
    /// Lend a private writable NX range until the first write or unmap.
    /// The desktop kernel must stop both roots before accepting this request.
    PrivateFork {
        /// Child's parked slot.
        slot: u32,
        /// Same address in parent and child.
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
    /// Only [`Stop::UserFault`] identifies a confirmed faulting user process.
    /// A rejected entry or inconsistent kernel context returns `None` and
    /// invalidates the whole invocation.
    /// The count includes only completed same-root calls before this stop.
    pub enter: fn(&mut Registers, Option<Linux>) -> Option<(Stop, u16)>,
    /// The checked direct owner may resolve an image miss only after a complete
    /// return to kernel context, without changing root or retaining buffers.
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub enter_primary: fn(
        &mut Registers,
        Option<Linux>,
        FaultRanges,
        &mut dyn FnMut(u64, u64) -> PrimaryFault,
    ) -> Option<(Stop, u16)>,
    /// May this stopped PIE root enter through the page-fault gate?
    #[cfg(all(feature = "demand-stack", not(target_os = "orbita")))]
    pub stack_owner: fn() -> bool,
    /// Can the stopped process be scheduled on two logical CPUs?
    #[cfg(feature = "parallel-quantum")]
    pub pair_available: fn() -> bool,
    /// Run a turn without exposing the peer to the SDK dispatch path.
    #[cfg(feature = "parallel-quantum")]
    pub enter_pair: EnterPair,
    /// Run one thread using its assigned CPU label.
    #[cfg(feature = "parallel-quantum")]
    pub enter_on: EnterOn,
    /// Bounded operation from the Orbita user-page ABI.
    pub pages: fn(u64, u64, u64, u64) -> bool,
    /// Commit one sparse image extent with its final rights. Copy the
    /// borrowed kernel bytes during this call and zero-fill the remainder.
    pub commit_image: fn(u64, u64, u32, &[u8]) -> bool,
    /// Map immutable image pages with matching rights or fresh zeroed private leaves.
    pub map_program: fn(ProgramMapping, u64, u32) -> bool,
    /// Copy from a readable guest interval.
    pub read: fn(u64, &mut [u8]) -> bool,
    /// Copy from a stopped member of the same address-space family.
    /// For shared display mappings only, never exposed as a syscall.
    pub read_parked: fn(u32, u64, &mut [u8]) -> bool,
    /// Store into a writable guest interval.
    pub write: fn(u64, &[u8]) -> bool,
    /// Clear a writable guest interval.
    pub clear: fn(u64, usize) -> bool,
    /// Monotonic nanoseconds on the kernel clock.
    pub now_ns: fn() -> u64,
    /// Wall time in nanoseconds since 1970 if available.
    pub wall_ns: fn() -> Option<u64>,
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
