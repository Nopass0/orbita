#![no_std]

//! The Orbita application ABI.
//!
//! This crate is the *single source of truth* shared by two sides:
//!
//! - the **kernel** implements the function-pointer table [`OrbAbi`] over
//!   its live services (filesystem, memory, time, network inventory) and
//!   passes a `*const OrbAbi` to every native application at entry;
//! - **applications** (via `orbita-sdk`) call through that table — the
//!   compiled app contains no kernel symbols, only C-ABI indirect calls.
//!
//! Everything crossing the boundary is `#[repr(C)]` with C ABI function
//! types, so kernel and app can be compiled in independent crates (and
//! later: different privileges). Bumping [`ABI_VERSION`] rejects binaries
//! built against an incompatible kernel at load time.
//!
//! # v1 scope
//!
//! stdout / exit-code · fs read/write/list/delete · memory alloc/free ·
//! monotonic time · OS info · network inventory. Graphics presentation,
//! sockets and process spawning arrive in later ABI revisions (see
//! `docs/roadmap.md`).

/// Version of the ABI table layout. Applications are rejected when their
/// compiled-in version differs from the kernel's.
pub const ABI_VERSION: u32 = 1;

pub mod appearance;
pub mod keyboard_layout;

/// Borrowed read-only byte string passed across the ABI.
#[repr(C)]
pub struct AbiStr {
    pub ptr: *const u8,
    pub len: usize,
}

impl AbiStr {
    /// View the borrowed bytes as a `str` slice (kernel-validated input).
    ///
    /// # Safety
    /// `ptr` must point to `len` initialized, readable UTF-8 bytes for
    /// the duration of the call. Do not use on unvalidated guest input.
    pub unsafe fn as_str(&self) -> &str {
        unsafe {
            let bytes = core::slice::from_raw_parts(self.ptr, self.len);
            core::str::from_utf8_unchecked(bytes)
        }
    }
}

/// Status codes (0 = success). Some operations return their negation; see [`nr`].
#[repr(i32)]
pub enum AbiStatus {
    Ok = 0,
    /// A buffer passed by the caller was too small.
    BufferTooSmall = 1,
    /// The requested path does not exist.
    NotFound = 2,
    /// An I/O or internal kernel error.
    IoError = 3,
    /// The call is not implemented by this kernel build.
    Unsupported = 4,
    /// Malformed argument (invalid path, bad handle...).
    InvalidArgument = 5,
    /// Descriptor is closed, out of session, or lacks the requested access.
    BadDescriptor = 6,
    /// The current session cannot open another descriptor.
    DescriptorLimit = 7,
}

/// The Orbita application ABI table.
///
/// The kernel fills one static instance and passes `*const OrbAbi` to the
/// application entry point `orb_main(abi: *const OrbAbi) -> i32`.
///
/// Every entry uses the **`sysv64`** calling convention: applications are
/// built for `x86_64-unknown-none` (SysV), while the kernel target
/// (`x86_64-unknown-uefi`) defaults to Win64 — pinning the convention in
/// the table type keeps both sides in agreement without wrapper thunks.
#[repr(C)]
pub struct OrbAbi {
    /// [`ABI_VERSION`] of the kernel implementation.
    pub abi_version: u32,

    /// Append a line to the application's stdout (terminal + serial log).
    pub stdout_write: extern "sysv64" fn(line: AbiStr),

    /// Read a whole file into `buf` (cap bytes); writes the actual length
    /// through `out_len`. Returns an [`AbiStatus`] value.
    pub fs_read: extern "sysv64" fn(path: AbiStr, buf: *mut u8, cap: usize, out_len: *mut usize) -> i32,
    /// Write (create/replace) a file with the given bytes.
    pub fs_write: extern "sysv64" fn(path: AbiStr, data: AbiStr) -> i32,
    /// List a directory as newline-separated names into `buf`.
    pub fs_list: extern "sysv64" fn(path: AbiStr, buf: *mut u8, cap: usize, out_len: *mut usize) -> i32,
    /// Delete a file or (empty) directory.
    pub fs_delete: extern "sysv64" fn(path: AbiStr) -> i32,

    /// Allocate `size` bytes with `align` alignment for the application.
    pub mem_alloc: extern "sysv64" fn(size: usize, align: usize) -> *mut u8,
    /// Free a block previously returned by `mem_alloc`.
    pub mem_free: extern "sysv64" fn(ptr: *mut u8, size: usize, align: usize),

    /// Monotonic milliseconds since boot.
    pub time_ms: extern "sysv64" fn() -> u64,

    /// Human-readable OS/kernel summary into `buf` (version, renderer,
    /// memory, CPUs). Writes actual length through `out_len`.
    pub os_info: extern "sysv64" fn(buf: *mut u8, cap: usize, out_len: *mut usize) -> i32,

    /// Network interface summary (one line per interface, `\n`-separated).
    pub net_interfaces: extern "sysv64" fn(buf: *mut u8, cap: usize, out_len: *mut usize) -> i32,

    /// Report the application's exit code before returning from `orb_main`.
    /// The kernel reads this (more robust than the raw rax return across
    /// the two calling conventions).
    pub report_exit: extern "sysv64" fn(code: i32),
}

// The table is plain shared data; both sides only read function pointers.
unsafe impl Send for OrbAbi {}
unsafe impl Sync for OrbAbi {}

// ---------------------------------------------------------------------------
// ABI v2: syscall transport (stage A, roadmap A.5).
//
// Ring-3 applications reach the kernel through the `syscall` instruction
// instead of the function table (which is inherently a ring-0 construct:
// it hands kernel code pointers to untrusted code). One register argument
// travels per syscall: `rdi` = pointer to a [`SyscallReq`] block owned by
// the caller; the kernel fills `ret`. The block must live in the
// application's user-mapped region — the kernel validates the pointer
// range before dereferencing.
// ---------------------------------------------------------------------------

/// Syscall operation numbers (ABI v2 transport).
pub mod nr {
    /// Emit one stdout line: `a1` = bytes ptr, `a2` = len.
    pub const STDOUT_WRITE: u64 = 1;
    /// Read a file: `a1`/`a2` = path ptr/len, `a3` = buf, `a4` = cap.
    /// Legacy: `ret` = byte length or a positive status (ambiguous).
    /// New callers should use [`FS_READ_SIGNED`].
    pub const FS_READ: u64 = 2;
    /// Replace a regular file: `a1`/`a2` = UTF-8 path ptr/len,
    /// `a3`/`a4` = data ptr/len. Returns zero on success or a positive
    /// [`crate::AbiStatus`]. A missing parent reports NotFound; malformed
    /// paths and directory targets report InvalidArgument. This is not a
    /// descriptor write or a guarantee that data has reached disk.
    pub const FS_WRITE: u64 = 3;
    /// Legacy directory listing: like [`FS_READ`], entries `\n`-separated.
    pub const FS_LIST: u64 = 4;
    /// Delete a path: `a1`/`a2` = path ptr/len.
    pub const FS_DELETE: u64 = 5;
    /// Read a file: `a1`/`a2` are the path pointer/length, `a3`/`a4` the buffer pointer/capacity.
    /// A null buffer with zero capacity probes the required length. The return value is a
    /// nonnegative byte count (including zero), or a negated [`crate::AbiStatus`].
    /// Check [`FS_SIGNED_CAPS`] first: older kernels return a positive code for unknown ops.
    pub const FS_READ_SIGNED: u64 = 12;
    /// List a directory using [`FS_READ_SIGNED`]'s contract. Entries end in a newline,
    /// and directory names are suffixed with `/`.
    pub const FS_LIST_SIGNED: u64 = 13;
    /// Query support for signed filesystem byte counts (no arguments).
    /// Supported kernels return [`FS_SIGNED_V1`]; an old kernel returns positive Unsupported.
    pub const FS_SIGNED_CAPS: u64 = 14;
    /// The exact reply from [`FS_SIGNED_CAPS`] for the documented V1 contract.
    pub const FS_SIGNED_V1: u64 = 0x4f52_4246_5300_0001;
    /// Query the exact V1 read-descriptor contract, with no arguments.
    pub const FS_FD_CAPS: u64 = 15;
    /// Open UTF-8 path `a1`/`a2` for reading; `a3` flags and `a4` must be zero.
    /// Returns a positive session-local token or a negated status.
    pub const FS_FD_OPEN: u64 = 16;
    /// Read from token `a1` into `a2` for at most `a3` bytes with `a4` zero.
    /// Returns actual count, zero at EOF, or a negated status.
    pub const FS_FD_READ: u64 = 17;
    /// Close token `a1`; unused arguments must be zero. Zero or negated status.
    pub const FS_FD_CLOSE: u64 = 18;
    /// Seek capability query; an exact signature distinguishes older kernels.
    pub const FS_SEEK_CAPS: u64 = 29;
    /// Seek token a1 by signed delta a2 from origin a3.
    pub const FS_SEEK: u64 = 30;
    /// Exact capability response.
    pub const FS_SEEK_V1: u64 = 0x4f52425345000001;
    /// Query UTF-8 path a1/a2 in the guest volume. Returns 0 (missing), 1
    /// (present, including directories), or a negative status.
    pub const FS_EXISTS: u64 = 31;
    /// Query the sequential write-descriptor contract, with no arguments.
    pub const FS_FD_WRITE_CAPS: u64 = 32;
    /// Create or truncate the UTF-8 path at a1/a2, leaving a3/a4 zero.
    /// Returns a positive write-only token or a negated status.
    pub const FS_FD_CREATE: u64 = 33;
    /// Write a3 bytes from a2 to token a1, with a4 zero.
    /// Returns a count or a negated status; error leaves position unchanged.
    pub const FS_FD_WRITE: u64 = 34;
    /// Exact reply for the sequential-write V1 contract; absent on Live USB.
    pub const FS_FD_WRITE_V1: u64 = 0x4f52_4246_5700_0001;
    /// Maximum bytes accepted by one V1 descriptor write.
    pub const FS_FD_WRITE_MAX: u64 = 64 * 1024;
    /// Query the append-existing descriptor contract with no arguments.
    pub const FS_FD_APPEND_CAPS: u64 = 35;
    /// Open an existing regular file (UTF-8 path a1/a2, a3/a4 zero).
    /// Returns a write-only token for FS_FD_WRITE or a negated status.
    /// Each write uses then-current EOF; does not create or seek.
    pub const FS_FD_APPEND: u64 = 36;
    /// Exact append capability response; absent on Live USB.
    pub const FS_FD_APPEND_V1: u64 = 0x4f52_4246_4100_0001;
    /// Query append-or-create and writable position, without arguments.
    pub const FS_FD_APPEND_CREATE_CAPS: u64 = 37;
    /// Open UTF-8 path a1/a2 for append without truncating, creating if absent.
    /// Returns a write token or a negated status. Reserved a3/a4 must be zero.
    pub const FS_FD_APPEND_CREATE: u64 = 38;
    /// Return the absolute cursor of owned write token a1 or a negated status.
    /// Reserved a2/a3/a4 must be zero; the operation never seeks.
    pub const FS_FD_WRITE_POSITION: u64 = 39;
    /// Read-only appearance snapshot; all four request arguments must be zero.
    /// Returns an `appearance::Snapshot` encoded as one tagged register.
    pub const APPEARANCE_SNAPSHOT: u64 = 40;
    /// Path metadata: `a1`/`a2` = path ptr/len, `a3` = writable [`crate::FileStat`]
    /// ptr, `a4` = its byte size. Returns zero or a negated status.
    pub const FS_STAT: u64 = 41;
    /// Create a directory and missing parents: `a1`/`a2` = path ptr/len,
    /// `a3`/`a4` reserved zero. Returns zero or a negated status.
    pub const FS_MKDIR: u64 = 42;
    /// Rename `a1`/`a2` to `a3`/`a4` (both UTF-8 path ptr/len). Returns zero
    /// or a negated status; an existing destination is replaced.
    pub const FS_RENAME: u64 = 43;
    /// Exact capability response; absent on Live USB.
    pub const FS_FD_APPEND_CREATE_V1: u64 = 0x4f52_4246_4300_0001;
    /// Exact feature response for read-only session-local descriptors.
    pub const FS_FD_V1: u64 = 0x4f52_4246_4400_0001;
    /// Maximum capacity of a single read through a V1 descriptor.
    pub const FS_FD_READ_MAX: u64 = 64 * 1024;
    /// Monotonic milliseconds since boot. `ret` = value.
    pub const TIME_MS: u64 = 8;
    /// OS summary: `a1` = buf, `a2` = cap. `ret` = length or negative status.
    pub const OS_INFO: u64 = 9;
    /// Network interface summary: `a1` = buf, `a2` = cap.
    pub const NET_INTERFACES: u64 = 10;
    /// Terminate the application: `a1` = exit code. Does not return.
    pub const EXIT: u64 = 11;
    /// TCP connect: `a1` = IPv4 (big-endian u32), `a2` = port.
    /// `ret` = socket id, or negative status.
    pub const SOCKET_CONNECT: u64 = 20;
    /// Send on a socket: `a1` = id, `a2` = data ptr, `a3` = len (≤512).
    pub const SOCKET_SEND: u64 = 21;
    /// Receive from a socket (snapshot): `a1` = id, `a2` = buf, `a3` = cap.
    /// `ret` = length (0 = nothing yet), negative when closed.
    pub const SOCKET_RECV: u64 = 22;
    /// Close a socket (FIN): `a1` = id.
    pub const SOCKET_CLOSE: u64 = 23;
    /// Socket state: `a1` = id. `ret` = 1 when ESTABLISHED/CLOSE-WAIT.
    pub const SOCKET_STATE: u64 = 24;
}

/// Metadata written by [`nr::FS_STAT`] into a caller-provided block.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FileStat {
    /// Size of a regular file in bytes; zero for a directory.
    pub size: u64,
    /// One for a directory, zero for a regular file.
    pub kind: u32,
    /// Reserved for a compatible future extension; the kernel writes zero.
    pub reserved: u32,
}

/// Byte size expected in `a4` of [`nr::FS_STAT`].
pub const FILE_STAT_SIZE: u64 = core::mem::size_of::<FileStat>() as u64;

/// Register-level syscall request block (one per call, on the caller stack).
#[repr(C)]
pub struct SyscallReq {    /// Operation: one of [`nr`].
    pub nr: u64,
    /// Operation arguments (pointers are user-region addresses).
    pub a1: u64,
    pub a2: u64,
    pub a3: u64,
    pub a4: u64,
    /// Return value filled by the kernel.
    pub ret: u64,
}

impl SyscallReq {
    /// Fresh request for `op`.
    pub const fn new(op: u64) -> Self {
        Self { nr: op, a1: 0, a2: 0, a3: 0, a4: 0, ret: 0 }
    }
}

/// Ceiling of the linked application image inside the user load region
/// (`0x1000_0000 .. APP_IMAGE_LIMIT`): the SDK's bump heap starts exactly
/// here, so the kernel loader must reject any ELF segment crossing it
/// (an image that big would silently corrupt the application's own heap
/// statics).
///
/// Shared contract between `orbita-build` (linker base), the kernel ELF
/// loader and `orbita-sdk` (`RegionHeap::BASE`).
pub const APP_IMAGE_LIMIT: u64 = 0x1008_0000;


/// Returns whether a buffer at `start` of `len` bytes fits the half-open
/// address `region`. A zero-length buffer may end at the upper boundary,
/// but the pointer must never be null. Length is bounded by `isize::MAX`
/// for Rust slice construction. This checks numbers, not page mappings.
///
/// ```
/// use orbita_abi::buffer_fits;
/// assert!(buffer_fits(0x1000..0x2000, 0x1fff, 1));
/// assert!(!buffer_fits(0x1000..0x2000, 0x1fff, 2));
/// ```
pub fn buffer_fits(region: core::ops::Range<u64>, start: u64, len: u64) -> bool {
    start != 0
        && len <= isize::MAX as u64
        && start >= region.start
        && start.checked_add(len).is_some_and(|end| end <= region.end)
}

#[cfg(test)]
mod memory_tests {
    use super::buffer_fits;

    #[test]
    fn buffers_handle_empty_ranges_endpoints_and_overflow() {
        assert!(buffer_fits(16..32, 16, 16));
        assert!(buffer_fits(16..32, 32, 0));
        assert!(!buffer_fits(16..32, 32, 1));
        assert!(!buffer_fits(16..32, 15, 0));
        assert!(!buffer_fits(0..32, 0, 0));
        assert!(!buffer_fits(16..u64::MAX, u64::MAX - 2, 4));
        assert!(!buffer_fits(16..u64::MAX, 16, isize::MAX as u64 + 1));
    }

    #[test]
    fn file_stat_layout_is_stable() {
        use crate::{FileStat, FILE_STAT_SIZE};
        assert_eq!(core::mem::size_of::<FileStat>(), 16);
        assert_eq!(FILE_STAT_SIZE, 16);
        assert_eq!(core::mem::offset_of!(FileStat, kind), 8);
        assert_eq!(FileStat::default(), FileStat { size: 0, kind: 0, reserved: 0 });
    }
}
