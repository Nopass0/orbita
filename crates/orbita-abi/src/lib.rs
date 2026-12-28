#![no_std]

//! The Orbita application ABI.
//!
//! This crate is the *single source of truth* shared by two sides:
//!
//! - the **kernel** implements the x86-64 function-pointer table `OrbAbi` over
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
pub mod context;
pub mod system;
pub mod image;
pub mod keyboard_layout;
pub mod localization;
pub mod notification;
pub mod shell_actions;
pub mod window;

/// Action words returned by [`nr::VIEW_EVENT`] and [`nr::VIEW_WAIT`].
/// The low 32 bits are a one-based index. Zero high bits preserve ordinary
/// buttons. A progress click carries its value plus one in the high bits.
pub mod view_action {
    /// An OV02 frame view receives source pixels, never screen coordinates.
    /// The tag and zero low word keep these distinct from all OV01 actions.
    pub fn frame_click(x: u16, y: u16) -> Option<u64> {
        if x >= 1280 || y >= 720 { return None; }
        Some(0x4600_0000_0000_0000 | u64::from(x) << 40 | u64::from(y) << 24)
    }

    /// Decode a click from a standalone opted-in frame view.
    pub fn decode_frame_click(raw: u64) -> Option<(u16, u16)> {
        let x = (raw >> 40) as u16;
        let y = (raw >> 24) as u16;
        (frame_click(x, y)? == raw).then_some((x, y))
    }

    #[cfg(test)]
    #[test]
    fn frame_words_have_no_overlap_with_actions_or_errors() {
        for (x, y) in [(0, 0), (1279, 719), (14, 255), (256, 1)] {
            let raw = frame_click(x, y).unwrap();
            assert_eq!(decode_frame_click(raw), Some((x, y)));
            assert_eq!(decode(raw), None);
            assert_eq!(decode_frame_click(raw | 1), None);
            assert_eq!(decode_frame_click(raw ^ (1 << 63)), None);
        }
        for raw in [0, 1, progress(2, 500).unwrap(), u64::MAX,
            0x4600_0000_0000_0000 | (1280 << 40), 0x4600_0000_0000_0000 | (720 << 24)] {
            assert_eq!(decode_frame_click(raw), None);
        }
        assert!(frame_click(1280, 0).is_none() && frame_click(0, 720).is_none());
    }

    /// Encode a normalized progress click for a registered OV01 action.
    pub fn progress(index: u64, value: u16) -> Option<u64> {
        if !(1..=32).contains(&index) || value > 1000 { return None; }
        Some(index | ((u64::from(value) + 1) << 32))
    }

    /// Return a zero-based binding slot and optional progress value.
    /// Timeouts, close, errors and out-of-range words are not actions.
    pub fn decode(raw: u64) -> Option<(usize, Option<u16>)> {
        let index = raw as u32;
        if !(1..=32).contains(&index) { return None; }
        let value = match raw >> 32 {
            0 => None,
            n @ 1..=1001 => Some((n - 1) as u16),
            _ => return None,
        };
        Some(((index - 1) as usize, value))
    }

    #[cfg(test)]
    #[test]
    fn progress_round_trip_and_reserved_words() {
        for i in [1, 32] {
            assert_eq!(decode(i), Some(((i - 1) as usize, None)));
            for value in 0..=1000 {
                assert_eq!(decode(progress(i, value).unwrap()), Some(((i - 1) as usize, Some(value))));
            }
        }
        for word in [0, 33, 1 << 32, (1002 << 32) | 1, (1 << 56) | 1, u64::MAX] {
            assert_eq!(decode(word), None);
        }
        assert!(progress(0, 0).is_none() && progress(33, 1).is_none() && progress(1, 1001).is_none());
    }
}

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
    /// The resource is held by another owner (advisory locks).
    Busy = 8,
    /// The TCP retry budget was exhausted.
    TimedOut = 10,
    /// Peer sent TCP RST.
    ConnectionReset = 11,
    /// Permission bits or identity forbid the operation.
    PermissionDenied = 12,
    /// A blocking operation was interrupted by a deliverable signal.
    Interrupted = 13,
    /// An exclusive create found an existing entry, including a symlink.
    AlreadyExists = 14,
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
/// Other architectures use the data-only modules of this crate. They
/// must not export a v1 table whose calling convention they can't honor.
#[cfg(target_arch = "x86_64")]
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
#[cfg(target_arch = "x86_64")]
unsafe impl Send for OrbAbi {}
#[cfg(target_arch = "x86_64")]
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
    /// Create the UTF-8 path at a1/a2. a3=0 creates or truncates, a3=1
    /// creates exclusively without following the final component. a4=0.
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
    /// Wall-clock Unix time: `ret` = whole seconds since
    /// 1970-01-01T00:00:00 UTC read from the CMOS RTC, or a negated
    /// [`crate::AbiStatus::IoError`] when the RTC reports impossible
    /// calendar fields. All four request arguments are zero for a read.
    /// A version probe uses `a1 = TIME_UNIX_V1` and the other arguments zero.
    ///
    /// QEMU's default RTC base is UTC; `-rtc base=localtime` (used by the
    /// desktop runner) makes the value follow local time instead.
    pub const TIME_UNIX: u64 = 44;
    /// Exact read-only capability response for the wall-clock ABI.
    pub const TIME_UNIX_V1: u64 = 0x4f52_4254_5500_0001;
    /// Register a user instruction range and a user-mode timer upcall.
    pub const THREAD_QUANTUM: u64 = 45;
    /// Consume the user instruction pointer saved for the current upcall.
    pub const THREAD_RESUME_PC: u64 = 46;
    /// Query or copy packed argv (0), environment (1), or raw UTF-8 cwd (2).
    pub const PROCESS_START: u64 = 47;
    /// Run a child package synchronously: `a1`/`a2` = package path in the
    /// guest volume, `a3`/`a4` = packed argv (NUL-terminated, `argv[0]` first;
    /// zero/zero means no arguments). The parent is suspended and resumed
    /// afterwards. Returns the child exit code, or a negated status.
    pub const PROCESS_SPAWN: u64 = 48;
    /// Query or copy the most recent child's captured output: `a1` = section
    /// (0 stdout, 1 stderr), `a2`/`a3` = buffer ptr/cap (zero/zero probes the
    /// length). Returns the byte length or `u64::MAX`. Both channels are binary.
    pub const PROCESS_CHILD_OUTPUT: u64 = 49;
    /// OS summary: `a1` = buf, `a2` = cap. `ret` = length or negative status.
    pub const OS_INFO: u64 = 9;
    /// Network interface summary: `a1` = buf, `a2` = cap.
    pub const NET_INTERFACES: u64 = 10;
    /// Terminate the application: `a1` = exit code. Does not return.
    pub const EXIT: u64 = 11;
    /// TCP connect: a1 IPv4 (big-endian u32), a2 port, a3 TTL (zero selects 64).
    /// `ret` = socket id, or negative status.
    pub const SOCKET_CONNECT: u64 = 20;
    /// Send on a socket: `a1` = id, `a2` = data ptr, `a3` = len (≤512).
    /// `ret` = accepted byte count, zero on queue failure or a negative status.
    /// a4 = 1 marks the final transmitted byte urgent.
    pub const SOCKET_SEND: u64 = 21;
    /// Receive from a socket (snapshot): `a1` = id, `a2` = buf, `a3` = cap.
    /// `ret` = length (0 = nothing yet), negative when closed.
    pub const SOCKET_RECV: u64 = 22;
    /// Close a socket (FIN): `a1` = id.
    pub const SOCKET_CLOSE: u64 = 23;
    /// Socket state: `a1` = id. `ret` = 1 when ESTABLISHED/CLOSE-WAIT.
    pub const SOCKET_STATE: u64 = 24;
    /// TCP listen: `a1` = IPv4 (big-endian u32; zero uses the first Ethernet
    /// address), `a2` = port, `a3`/`a4` zero. `ret` = listener id or negative.
    pub const SOCKET_LISTEN: u64 = 50;
    /// Accept on listener `a1` (`a2`/`a3`/`a4` zero). `ret` = socket id, zero
    /// when nothing is pending yet, or a negative status.
    pub const SOCKET_ACCEPT: u64 = 51;
    /// Peer of socket `a1` into `a2` (6 bytes: IPv4 then big-endian port),
    /// `a3` >= 6, `a4` zero. `ret` = 6 or a negative status.
    pub const SOCKET_PEER: u64 = 52;
    /// UDP bind: `a1` = IPv4 (big-endian u32; zero uses the first Ethernet
    /// address), `a2` = port, `a3`/`a4` zero. `ret` = endpoint id or negative.
    pub const SOCKET_UDP_BIND: u64 = 53;
    /// UDP send: `a1` = id, `a2`/`a3` = payload ptr/len (≤1472), `a4` = ptr to
    /// 6 bytes of destination (IPv4 then big-endian port), or zero to use the
    /// peer set by [`SOCKET_UDP_CONNECT`]. `ret` = sent length.
    pub const SOCKET_UDP_SEND: u64 = 54;
    /// UDP receive: `a1` = id, `a2`/`a3` = buffer ptr/cap, `a4` = optional ptr
    /// for the 6-byte source. `ret` = datagram length (0 is valid), `u64::MAX`
    /// when nothing is queued, or a negative status.
    pub const SOCKET_UDP_RECV: u64 = 55;
    /// Release a UDP endpoint: `a1` = id, other arguments zero.
    pub const SOCKET_UDP_CLOSE: u64 = 56;
    /// Resolve an IPv4 name: `a1`/`a2` = UTF-8 name ptr/len. Numeric names
    /// return directly; other names ask the interface gateway as DNS.
    /// `a3` = optional DNS server IPv4 (big-endian u32, zero = gateway),
    /// `a4` = optional DNS port (zero = 53). `ret` = IPv4 (big-endian u32)
    /// or a negated status.
    pub const SOCKET_RESOLVE: u64 = 57;
    /// Peek at queued socket data: `a1` = id, `a2`/`a3` = buffer ptr/cap.
    /// Returns the available byte count without consuming them.
    pub const SOCKET_PEEK: u64 = 58;
    /// Change permission bits: `a1`/`a2` = path ptr/len, `a3` = mode
    /// (0o7777 mask), `a4` zero. Returns zero or a negated status.
    pub const FS_CHMOD: u64 = 59;
    /// Advisory path lock: `a1`/`a2` = path ptr/len, `a3` = operation
    /// (0 unlock, 1 exclusive try-lock, 2 shared try-lock), `a4` zero.
    /// Returns zero or a negated status (ResourceBusy when held).
    pub const FS_LOCK: u64 = 60;
    /// Set a TCP socket's IPv4 TTL: `a1` = id, `a2` = 1..255. Zero or a
    /// negated status.
    pub const SOCKET_SET_TTL: u64 = 61;
    /// Get a TCP socket's IPv4 TTL: `a1` = id. Returns the TTL or zero.
    pub const SOCKET_GET_TTL: u64 = 62;
    /// Set a UDP endpoint's IPv4 TTL (same arguments as `SOCKET_SET_TTL`).
    pub const SOCKET_UDP_SET_TTL: u64 = 63;
    /// Get a UDP endpoint's IPv4 TTL. Returns the TTL or zero.
    pub const SOCKET_UDP_GET_TTL: u64 = 64;
    /// Join a multicast group: `a1` = UDP id, `a2` = group IPv4
    /// (big-endian u32), `a3` = optional interface IPv4 (zero = any),
    /// `a4` zero. Returns zero or a negated status.
    pub const SOCKET_JOIN_MULTICAST: u64 = 65;
    /// Leave a multicast group (same arguments as join).
    pub const SOCKET_LEAVE_MULTICAST: u64 = 66;
    /// Set local multicast delivery: `a1` = UDP id, `a2` = 0/1.
    pub const SOCKET_SET_MULTICAST_LOOP: u64 = 67;
    /// Get local multicast delivery: `a1` = UDP id. Returns 0/1.
    pub const SOCKET_GET_MULTICAST_LOOP: u64 = 68;
    /// Console input: `a1`/`a2` = buffer ptr/cap, `a3`/`a4` zero. Drains the
    /// PS/2 controller and copies pending ASCII bytes (Enter is `\n`,
    /// backspace is 0x08). Zero means pending, -9 means closed input (EOF).
    pub const STDIN_READ: u64 = 69;
    /// Same arguments and result as SOCKET_UDP_RECV, preserving the datagram.
    pub const SOCKET_UDP_PEEK: u64 = 70;
    /// Native process identity for the current launch (no arguments).
    pub const PROCESS_ID: u64 = 71;
    /// Run a child with explicit parameters. a1/a2 name the package, a3/a4
    /// hold the address and length of a launch packet (see orbita-process).
    /// Returns PID in bits 32..62 and exit status in bits 0..31, or a negative error.
    pub const PROCESS_SPAWN_EX: u64 = 72;
    /// Write stderr bytes with the same pointer and length as STDOUT_WRITE.
    pub const STDERR_WRITE: u64 = 73;
    /// TCP half-close. a1 = endpoint, a2 = read (1), write (2), both (3).
    pub const SOCKET_SHUTDOWN: u64 = 74;
    /// TCP read into a2/a3. a4 = 0 normal, 1 peek, 2 wait-all snapshot,
    /// 3 urgent, 4 urgent peek, 5 immediate snapshot. For nonempty buffers,
    /// zero means EOF and -Busy means there is no data yet.
    pub const SOCKET_READ: u64 = 75;
    /// Local TCP IPv4 address and port in the same format as SOCKET_PEER.
    pub const SOCKET_LOCAL: u64 = 76;
    /// UDP receive filter. a1 = endpoint, a2 = packed IPv4, a3 = peer port.
    pub const SOCKET_UDP_CONNECT: u64 = 77;
    /// Create a symbolic link: `a1`/`a2` = link path, `a3`/`a4` = target
    /// UTF-8 bytes. The target need not exist. Returns zero or a negated status.
    pub const FS_SYMLINK: u64 = 78;
    /// Read a symbolic link without following it: `a1`/`a2` = path,
    /// `a3` = buffer, `a4` = capacity. A null buffer with zero capacity
    /// probes the target length. Returns the byte count or a negated status.
    pub const FS_READLINK: u64 = 79;
    /// Resize a regular file: `a1`/`a2` = path, `a3` = new size, `a4` zero.
    /// Returns zero or a negated status.
    pub const FS_TRUNCATE: u64 = 80;
    /// Flush one regular file: `a1`/`a2` = path, `a3`/`a4` zero.
    pub const FS_FSYNC: u64 = 81;
    /// Resize a descriptor's regular file: `a1` = write token, `a2` = size,
    /// `a3`/`a4` zero. Returns zero or a negated status.
    pub const FS_FD_TRUNCATE: u64 = 82;
    /// Flush a descriptor's regular file: `a1` = token, `a2`/`a3`/`a4` zero.
    pub const FS_FD_FSYNC: u64 = 83;
    /// Metadata of a descriptor's file: `a1` = token, `a2` = writable
    /// [`crate::FileStat`] pointer, `a3` = its byte size, `a4` zero.
    pub const FS_FD_STAT: u64 = 84;
    /// Change a descriptor's file permissions: `a1` = token, `a2` = mode
    /// (0o7777 mask), `a3`/`a4` zero.
    pub const FS_FD_CHMOD: u64 = 85;
    /// Number of pending console bytes (no arguments). Does not consume them.
    pub const STDIN_PENDING: u64 = 86;
    /// Open an existing regular file for sequential writing at offset zero:
    /// `a1`/`a2` = path, `a3`/`a4` zero. Returns a positive token.
    pub const FS_FD_OPEN_WRITE: u64 = 87;
    /// Create a hard link: `a1`/`a2` = existing path, `a3`/`a4` = new path.
    pub const FS_LINK: u64 = 88;
    /// Open an existing regular file for reading and writing at offset zero:
    /// `a1`/`a2` = path, `a3`/`a4` zero. Returns a positive token.
    pub const FS_FD_OPEN_RDWR: u64 = 89;
    /// Duplicate a live token without reopening the inode: `a1` = token,
    /// `a2` = minimum new token (at least this value, like F_DUPFD),
    /// `a3`/`a4` zero. The duplicate shares the open file description, so
    /// both tokens use one cursor and access mode. Returns a positive token
    /// or a negated status.
    pub const FS_FD_DUP: u64 = 90;
    /// Store owner/group ids for a path: `a1`/`a2` = path, `a3` = uid,
    /// `a4` = gid. `u32::MAX` leaves that field unchanged. The VFS records
    /// ownership but does not enforce it. Returns zero or a negated status.
    pub const FS_CHOWN: u64 = 91;
    /// Store owner/group ids through a live descriptor: `a1` = token,
    /// `a2` = uid, `a3` = gid, `a4` zero. Returns zero or a negated status.
    pub const FS_FD_CHOWN: u64 = 92;
    /// Readiness of a TCP endpoint: `a1` = id, `a2`/`a3`/`a4` zero.
    /// Returns bit 0 readable, bit 1 writable, bit 2 hangup, bit 3 urgent, or a negated
    /// status for an unknown or fully closed endpoint.
    pub const SOCKET_TCP_POLL: u64 = 93;
    /// Readiness of a UDP endpoint: `a1` = id, `a2`/`a3`/`a4` zero.
    /// Returns the same readiness bits or a negated status.
    pub const SOCKET_UDP_POLL: u64 = 94;
    /// TCP urgent inline delivery: a1 endpoint, a2 0/1, a3/a4 zero.
    pub const SOCKET_TCP_INLINE: u64 = 95;
    /// TCP unacknowledged byte limit, a1 endpoint and a2 in 1..=65535.
    pub const SOCKET_TCP_SNDBUF: u64 = 96;
    /// a1 TCP endpoint, a2 idle seconds (0 disables), a3 interval seconds, a4 count.
    pub const SOCKET_TCP_KEEPALIVE: u64 = 97;
    /// Wait for NIC, local traffic or a timer. a1 absolute ms (0 unlimited),
    /// a2 check-only for a runnable sibling. Returns 1 on wake, 0 if idle.
    pub const SOCKET_WAIT: u64 = 98;
    /// a1 stream, a2 1 NODELAY, 2 receive limit, 3 reset, 4 query outstanding,
    /// a3 value. Query returns 0 or 1, setters return 0 or negative status.
    pub const SOCKET_TCP_CONTROL: u64 = 99;
    /// Effective user id of the current launch (no arguments).
    pub const PROCESS_UID: u64 = 100;
    /// Effective group id of the current launch (no arguments).
    pub const PROCESS_GID: u64 = 101;
    /// Replace the effective identity: `a1` = uid, `a2` = gid, `a3`/`a4`
    /// zero. `u32::MAX` leaves a field unchanged. Root may change either
    /// field; non-root may switch to its current or saved id. Returns zero or
    /// a negated status.
    pub const PROCESS_SET_IDENTITY: u64 = 102;
    /// IPv6 TCP active open: `a1` = local 18-byte endpoint (16 address bytes
    /// then big-endian port), `a2` = peer endpoint, `a3` = TTL, `a4` zero.
    /// Returns the endpoint id or a negated status.
    pub const SOCKET6_TCP_CONNECT: u64 = 103;
    /// IPv6 TCP listener: `a1` = local 18-byte endpoint, `a2`/`a3`/`a4`
    /// zero. Returns the endpoint id or a negated status.
    pub const SOCKET6_TCP_LISTEN: u64 = 104;
    /// Local IPv6 endpoint: `a1` = id, `a2` = 18-byte output, `a3`/`a4`
    /// zero. Returns 18 or a negated status.
    pub const SOCKET6_LOCAL: u64 = 105;
    /// Peer IPv6 endpoint: `a1` = id, `a2` = 18-byte output, `a3`/`a4`
    /// zero. Returns 18 or a negated status.
    pub const SOCKET6_PEER: u64 = 106;
    /// IPv6 UDP bind: `a1` = local 18-byte endpoint, `a2`/`a3`/`a4` zero.
    /// Returns the UDP6 endpoint id or a negated status.
    pub const SOCKET6_UDP_BIND: u64 = 107;
    /// IPv6 UDP connect: `a1` = id, `a2` = peer 18-byte endpoint.
    pub const SOCKET6_UDP_CONNECT: u64 = 108;
    /// IPv6 UDP send: `a1` = id, `a2`/`a3` = payload ptr/len (≤1472),
    /// `a4` = destination 18-byte endpoint. Returns the sent length.
    pub const SOCKET6_SENDTO: u64 = 109;
    /// IPv6 UDP receive: `a1` = id, `a2`/`a3` = buffer ptr/cap,
    /// `a4` = optional source 18-byte output. Returns the length, or
    /// `u64::MAX` when nothing is queued.
    pub const SOCKET6_RECV: u64 = 110;
    /// IPv6 UDP peek with the same arguments as [`SOCKET6_RECV`].
    pub const SOCKET6_PEEK: u64 = 111;
    /// Read an access ACL: `a1`/`a2` = path ptr/len, `a3` = 8-byte entry
    /// buffer, `a4` = buffer capacity. Entries are `{tag u16, perms u8,
    /// pad u8, id u32}` little-endian. With `a3 == 0`/`a4 == 0` it returns
    /// the entry count (0 when no ACL is stored).
    pub const ACL_GET: u64 = 112;
    /// Replace an access ACL: `a1`/`a2` = path ptr/len, `a3` = entries,
    /// `a4` = count. A zero count removes the extended ACL.
    pub const ACL_SET: u64 = 113;
    /// First Ethernet link-local IPv6 address: `a1` = 16-byte output,
    /// `a2` = capacity. Returns 1 on success, 0 when no link-local exists.
    pub const NET_IPV6_LINK_LOCAL: u64 = 114;
    /// Read a directory default ACL; arguments match [`ACL_GET`].
    pub const ACL_GET_DEFAULT: u64 = 115;
    /// Replace a directory default ACL; arguments match [`ACL_SET`].
    pub const ACL_SET_DEFAULT: u64 = 116;
    /// Read file capabilities: `a1`/`a2` = path ptr/len, `a3` = 8-byte
    /// output. Returns the number of bytes written (8).
    pub const CAP_GET: u64 = 117;
    /// Replace file capabilities: `a1`/`a2` = path ptr/len, `a3` = 8-byte
    /// little-endian bitmask. Root only.
    pub const CAP_SET: u64 = 118;
    /// Read the current process capability bitmask into an 8-byte buffer.
    pub const CAP_GET_PROC: u64 = 119;
    /// Replace the current process capability bitmask. Root only.
    pub const CAP_SET_PROC: u64 = 120;
    /// Read the global IPv6 address learned from RA into a 16-byte buffer.
    pub const NET_IPV6_GLOBAL: u64 = 121;
    /// Send one IPv6 router solicitation; returns 1 when queued.
    pub const NET_IPV6_ROUTER_SOLICIT: u64 = 122;
    /// Write six u32 credentials: euid, egid, ruid, rgid, suid, sgid.
    pub const PROCESS_CREDENTIALS: u64 = 123;
    /// Set real/effective/saved uid; `u32::MAX` keeps a field unchanged.
    pub const PROCESS_SETRESUID: u64 = 124;
    /// Set real/effective/saved gid; `u32::MAX` keeps a field unchanged.
    pub const PROCESS_SETRESGID: u64 = 125;
    /// Number of online CPUs, including the boot processor.
    pub const PROCESS_CPU_COUNT: u64 = 126;
    /// Join an IPv6 multicast group: `a1` = UDP6 id, `a2` = 16-byte group.
    pub const SOCKET6_JOIN_MULTICAST: u64 = 127;
    /// Leave an IPv6 multicast group (same arguments as join).
    pub const SOCKET6_LEAVE_MULTICAST: u64 = 128;
    /// Read file capability sets: `a1`/`a2` = path, `a3` = 24-byte output
    /// `{permitted, effective, inheritable}`. Root or owner with CAP_SETFCAP.
    pub const CAP_GET_SETS: u64 = 129;
    /// Replace file capability sets (same layout as [`CAP_GET_SETS`]).
    pub const CAP_SET_SETS: u64 = 130;
    /// Read `{permitted, effective, inheritable}` into a 24-byte buffer.
    pub const CAP_GET_PROC_SETS: u64 = 131;
    /// Replace process capability sets; unprivileged callers cannot gain
    /// permitted capabilities and must keep effective ⊆ permitted.
    pub const CAP_SET_PROC_SETS: u64 = 132;
    /// Resolve A and AAAA records: `a1`/`a2` = name, `a3` = output buffer,
    /// `a4` = capacity. Records are `[family, length, address]` pairs; returns
    /// the byte count or a negative status.
    pub const SOCKET_RESOLVE_HOST: u64 = 133;
    /// Reverse-resolve an IPv4 address (`a1` = host-order u32) into `a3`/`a4`
    /// as a NUL-free name; returns the byte count.
    pub const SOCKET_RESOLVE_PTR: u64 = 134;
    /// Create a pipe; returns its id or a negative status.
    pub const PIPE_CREATE: u64 = 135;
    /// Read from a pipe: `a1` = id, `a2` = buffer, `a3` = capacity. Returns
    /// bytes, 0 at EOF, or -BUSY when empty but the writer is open.
    pub const PIPE_READ: u64 = 136;
    /// Write to a pipe: `a1` = id, `a2` = data, `a3` = length. Returns the
    /// partial byte count or -BUSY when full.
    pub const PIPE_WRITE: u64 = 137;
    /// Close one end: `a1` = id, `a2` = 0 reader or 1 writer.
    pub const PIPE_CLOSE: u64 = 138;
    /// Pipe readiness bits: 1 readable, 2 writable, 4 writer closed,
    /// 8 reader closed. `a1` = id.
    pub const PIPE_STATUS: u64 = 139;
    /// Wait for PID/group selector `a1`. Options `a2` combine WNOHANG (1),
    /// WUNTRACED (2) and WCONTINUED (8). Write a four-byte status to `a3`.
    /// Only terminal statuses reap the child. Return PID, zero or a negative error.
    pub const PROCESS_WAIT: u64 = 140;
    /// Clone the caller's USER PML4 and app region into private persistent
    /// frames, verify byte equality, release the frames, and return 1 on
    /// success or 0 on failure. Stage-2 address-space enabler probe.
    pub const PROCESS_CLONE_SELFTEST: u64 = 141;
    /// Fork the caller with private page tables and copy-on-write APP pages.
    /// Returns the new PID to the parent and zero to the child. No arguments.
    pub const PROCESS_FORK: u64 = 142;
    /// Replace the calling ring-3 process image: `a1`/`a2` = package path,
    /// `a3`/`a4` = launch packet (same format as PROCESS_SPAWN_EX). Keeps the
    /// pid, parent, open pipes and identity; resets the user context to the
    /// new ELF entry. Returns only on failure (negative status). Stage-2.
    pub const PROCESS_EXEC: u64 = 143;
    /// Parent PID of the current process, zero for the native root.
    pub const PROCESS_PPID: u64 = 144;
    /// Group of PID a1 (zero selects self).
    pub const PROCESS_PGID: u64 = 145;
    /// Session of PID a1 (zero selects self).
    pub const PROCESS_SID: u64 = 146;
    /// Move PID a1 to group a2. Zero group creates a group led by a1.
    pub const PROCESS_SETPGID: u64 = 147;
    /// Create a new session and group.
    pub const PROCESS_SETSID: u64 = 148;
    /// Send signal a2 to signed PID/group selector a1, zero probes permission.
    pub const PROCESS_KILL: u64 = 149;
    /// Consume the caller's pending signal bits.
    pub const PROCESS_PENDING: u64 = 150;
    /// Synchronize blocked, caught and ignored bitsets (a1..a3).
    /// Set a4 to 1 for SA_NOCLDSTOP.
    pub const PROCESS_POLICY: u64 = 151;
    /// Read blocked (a1=0) or ignored (a1=1) bits after exec.
    pub const PROCESS_MASK: u64 = 152;
    /// Terminate self with signal a1 and report a POSIX signal wait status.
    pub const PROCESS_SIGNAL_EXIT: u64 = 153;
    /// Query (a2=0) or update (a2=1, a3=flags) file/pipe a1. Bit 19 is CLOEXEC.
    pub const FS_FD_FLAGS: u64 = 154;
    /// Publish a versioned desktop view (packet pointer and byte length).
    pub const VIEW_SHOW: u64 = 155;
    /// Poll a registered [action](crate::view_action), zero for pending and MAX for closed.
    pub const VIEW_EVENT: u64 = 156;
    /// Update one label (id pointer, length, text pointer, length).
    pub const VIEW_TEXT: u64 = 157;
    /// Reverse-resolve an IPv6 address: `a1`/`a2` point to 16 bytes (a2 = 16),
    /// `a3`/`a4` = output buffer ptr/capacity. Returns the host name length or
    /// a negative status.
    pub const SOCKET_RESOLVE_PTR6: u64 = 158;
    /// Read the process bounding-capability mask into 8 bytes at `a1`
    /// (`a2` must be at least 8; `a3`/`a4` zero). Returns 8 or a negative status.
    pub const CAP_GET_BOUNDING: u64 = 159;
    /// Drop capability number `a1` (0..63) from the bounding set irreversibly;
    /// `a2`/`a3`/`a4` must be zero. Requires uid 0 or effective CAP_SETPCAP.
    pub const CAP_DROP_BOUNDING: u64 = 160;
    /// Read the process ambient-capability mask into 8 bytes at `a1`
    /// (`a2` at least 8; `a3`/`a4` zero). Returns 8 or a negative status.
    pub const CAP_GET_AMBIENT: u64 = 161;
    /// Add capability `a1` to the ambient set; it must be in permitted,
    /// inheritable and bounding sets. `a2`/`a3`/`a4` zero.
    pub const CAP_AMBIENT_RAISE: u64 = 162;
    /// Remove capability `a1` from the ambient set. `a2`/`a3`/`a4` zero.
    pub const CAP_AMBIENT_LOWER: u64 = 163;
    /// Clear the whole ambient set. All request arguments must be zero.
    pub const CAP_AMBIENT_CLEAR: u64 = 164;
    /// Register the current ring-3 process's asynchronous signal trampoline
    /// address (`a1`) and dedicated user signal stack top (`a2`, 16-byte
    /// aligned); `a3`/`a4` must be zero. Both addresses must lie in the APP
    /// region. Returns 0 or a negative status.
    pub const PROCESS_SIGNAL_ENTRY: u64 = 165;
    /// Restore the user context saved when an asynchronous signal trampoline
    /// was entered. All request arguments must be zero. Does not return to
    /// the trampoline on success.
    pub const PROCESS_SIGNAL_RETURN: u64 = 166;
    /// Arm or disarm the per-process alarm: `a1` = absolute monotonic
    /// millisecond deadline (0 disarms). `a2`/`a3`/`a4` must be zero.
    /// Returns the previous deadline or a negative status.
    pub const PROCESS_ALARM: u64 = 167;
    /// Store owner/group ids for a symbolic link without following it:
    /// `a1`/`a2` = path ptr/len, `a3` = uid, `a4` = gid. `u32::MAX` leaves
    /// that field unchanged. Unlike [`FS_CHOWN`], the final symlink itself is
    /// updated instead of its target. Returns zero or a negated status.
    pub const FS_LCHOWN: u64 = 168;
    /// Path metadata without following the final symbolic link:
    /// `a1`/`a2` = path ptr/len, `a3` = writable [`crate::FileStat`] ptr,
    /// `a4` = [`crate::FILE_STAT_SIZE`]. For a symlink itself, `kind` is 2 and
    /// `size` is the length of its target. Returns zero or a negated status.
    pub const FS_LSTAT: u64 = 169;
    /// Wait for a registered view action or window close. `a1` = timeout in
    /// milliseconds: 0 waits until an action or close, 1..=60000 is the
    /// maximum wait. `a2`/`a3`/`a4` must be zero. Returns as [`VIEW_EVENT`]:
    /// [action](crate::view_action) for a click, 0 means the timeout
    /// elapsed or no event has arrived yet, and `u64::MAX` means the window
    /// is closed, the view is invalid, or the arguments are wrong.
    pub const VIEW_WAIT: u64 = 170;
    /// Request a whitelisted appearance preference after a desktop click.
    pub const VIEW_PREFERENCE: u64 = 171;
    /// Atomically update 1..=32 distinct text labels. `a1`/`a2` point to
    /// an OP01 packet (magic followed by pairs of u32 LE length-prefixed
    /// UTF-8 id and text fields), `a3`/`a4` are zero. Returns 0 or u64::MAX.
    pub const VIEW_PATCH: u64 = 172;
    /// Queue one desktop open request per delivered UI action. `a1`/`a2`
    /// hold the target name and byte length (up to 16), `a3`/`a4` the
    /// UTF-8 argument and length (up to 1024). Returns 0 or u64::MAX.
    pub const VIEW_OPEN: u64 = 173;
    /// Write UTF-8 to the desktop clipboard after one user action. `a1/a2`
    /// carry pointer and length, `a3/a4` must be zero. Never returns text.
    pub const VIEW_COPY: u64 = 174;
    /// Maximal UTF-8 payload of one [`VIEW_COPY`] request.
    pub const VIEW_COPY_LIMIT: usize = 4096;
    /// Read one focused Ctrl+V snapshot into (destination, capacity, 0, 0).
    /// Returns UTF-8 bytes copied, -1 if unavailable or -2 for a short buffer
    /// or oversized snapshot. A successful read consumes the authorization.
    pub const VIEW_PASTE: u64 = 193;
    /// One focused Ctrl+Shift+V in the factory Paint canvas. (0,0,0,0)
    /// requests the byte count once. The next (dst, exact_len, 0, 0)
    /// consumes that event and copies the complete image/png or no bytes.
    /// Returns a positive length, -1 if unavailable, -2 on size mismatch.
    pub const VIEW_PASTE_PNG: u64 = 198;
    /// Maximum encoded length of a desktop screenshot handed to Paint.
    pub const VIEW_PASTE_PNG_LIMIT: usize = 6 * 1024 * 1024;
    /// Publish a packed RGB24 video frame. Arguments are address, length, width and height.
    pub const VIEW_FRAME: u64 = 175;
    /// Bind a process to its SDK workspace, with no arguments.
    pub const WORKSPACE_SHOW: u64 = 176;
    /// Read the next workspace packet into an address and capacity.
    pub const WORKSPACE_RECV: u64 = 177;
    /// Return a response to a pending workspace packet, by address and length.
    pub const WORKSPACE_SEND: u64 = 178;
    /// Submit 1..=4096 mono i16 PCM samples at 8..=48 kHz to a media stream.
    pub const MEDIA_AUDIO: u64 = 179;
    /// Discard queued samples for this media window on pause, seek or close.
    pub const MEDIA_SILENCE: u64 = 180;
    /// Grow the calling process's private heap by a1 bytes, rounded up to pages.
    /// Returns the first new address or zero on failure. Remaining arguments are zero.
    pub const HEAP_GROW: u64 = 181;
    /// Enter another user context using a1 = pointer, a2 = byte length of
    /// [`crate::context::Registers`]. Returns a context stop reason or zero.
    pub const CONTEXT_RUN: u64 = 182;
    /// Commit, protect or unmap private user pages. See [`crate::context`].
    pub const USER_PAGES: u64 = 183;
    /// Return the calling browser's queued mono samples, excluding mixed DMA
    /// buffers. All arguments must be zero. Unavailable returns u64::MAX.
    pub const BROWSER_AUDIO_PENDING: u64 = 184;

    /// Fill a writable byte range (`a1`, `a2`) from the kernel CSPRNG.
    /// Set `a3` to [`RANDOM_FILL_V1`] and `a4` to zero. Only an exact
    /// [`RANDOM_FILL_V1`] reply indicates complete initialization. Neither
    /// zero nor a status code from a kernel predating this call qualifies.
    pub const RANDOM_FILL: u64 = 185;
    /// Post or replace a local notice. Title address, packed replace ID
    /// and title length, body address, body length. See [crate::notification].
    pub const NOTICE_POST: u64 = 186;
    /// Withdraw the caller's notice by local ID. The other words are zero.
    pub const NOTICE_CLOSE: u64 = 187;
    /// Assign a PNG to the caller's own visible view. a1 = bytes, a2 = length,
    /// a3 and a4 reserved. This never changes a package ID or an executable.
    pub const VIEW_ICON: u64 = 188;
    /// Control the caller's registered SDK window. No target ID or pointers.
    /// See [crate::window::Command] and [crate::window::ACCEPTED].
    pub const VIEW_WINDOW: u64 = 189;
    /// One private, framed channel between a document and its script worker.
    /// The worker cannot name a tab, process, file, socket, or other recipient.
    pub const SCRIPT_READ: u64 = 190;
    pub const SCRIPT_WRITE: u64 = 191;
    /// Read immutable runtime bytes into (a1, a2) from offset a3.
    pub const SCRIPT_BUNDLE: u64 = 192;
    /// Upper bound for one script request (4 MiB source plus 512 KiB framing).
    pub const SCRIPT_REQUEST_LIMIT: usize = 4_718_592;
    /// Upper bound for one reply.
    pub const SCRIPT_REPLY_LIMIT: usize = 524_288;
    /// Maximum bytes copied per runtime read.
    pub const SCRIPT_BUNDLE_CHUNK: usize = 256 * 1024;
    /// A parked read resumed. User memory was never pinned during the wait.
    pub const SCRIPT_READY: u64 = 0x4f42_5638_0000_0001;
    /// Matched one reply to the outstanding request.
    pub const SCRIPT_ACK: u64 = 0x4f42_5638_0000_0002;

    /// Begin a fresh, process-local JavaScript document. No worker image,
    /// executable path or network capability is accepted from the client.
    pub const REALM_OPEN: u64 = 194;
    /// Send a complete bounded packet (handle, address, byte count, zero).
    pub const REALM_SEND: u64 = 195;
    /// Receive a complete reply. Retry after SCRIPT_READY on a parked read.
    pub const REALM_RECV: u64 = 196;
    /// Close this generation only. A stale handle cannot cancel a new page.
    pub const REALM_CLOSE: u64 = 197;
    /// An opted-in interactive owner can present an RGB24 surface at Full HD.
    /// This is not a grant to submit browser replies or audio buffers.
    pub const fn window_frame_len(width: u64, height: u64) -> Option<usize> {
        rgb24_len(width, height, 1920, 1080)
    }

    /// Maximal encoded size of a window icon. Decoded dimensions have their
    /// own limits enforced before the PNG decoder allocates its output.
    pub const VIEW_ICON_MAX: usize = 256 * 1024;

    /// Reject invalid sizes and flags before accessing an application's memory.
    pub const fn view_icon_valid(len: u64, a3: u64, a4: u64) -> bool {
        len >= 33 && len <= VIEW_ICON_MAX as u64 && a3 == 0 && a4 == 0
    }

    #[test]
    fn view_icon_packet_is_bounded_and_additive() {
        assert_eq!((NOTICE_CLOSE, VIEW_ICON), (187, 188));
        for len in [0, 32, VIEW_ICON_MAX as u64 + 1, u64::MAX] {
            assert!(!view_icon_valid(len, 0, 0));
        }
        assert!(view_icon_valid(33, 0, 0));
        assert!(view_icon_valid(VIEW_ICON_MAX as u64, 0, 0));
        assert!(!view_icon_valid(1024, 1, 0));
        assert!(!view_icon_valid(1024, 0, 1));
    }

    /// Version tag shared by caller and kernel for [`RANDOM_FILL`].
    pub const RANDOM_FILL_V1: u64 = 0x4f52_4252_4e47_0001;
    /// Maximum bytes per [`RANDOM_FILL`] call. Larger buffers are chunked in user mode.
    pub const RANDOM_MAX: usize = 256;

    /// Validate the shape of a random request before mapping its output.
    pub const fn random_fill_len(len: u64, version: u64, reserved: u64) -> Option<usize> {
        if len == 0 || len > RANDOM_MAX as u64 || version != RANDOM_FILL_V1 || reserved != 0 {
            return None;
        }
        Some(len as usize)
    }

    #[test]
    fn random_fill_preserves_older_callers_and_bounds_each_request() {
        assert_eq!(super::ABI_VERSION, 1);
        assert_eq!(core::mem::size_of::<super::SyscallReq>(), 48);
        assert_eq!((BROWSER_AUDIO_PENDING, RANDOM_FILL), (184, 185));
        assert_eq!(random_fill_len(1, RANDOM_FILL_V1, 0), Some(1));
        assert_eq!(random_fill_len(256, RANDOM_FILL_V1, 0), Some(256));
        for len in [0, 257, u64::MAX] {
            assert_eq!(random_fill_len(len, RANDOM_FILL_V1, 0), None);
        }
        assert_eq!(random_fill_len(1, 0, 0), None);
        assert_eq!(random_fill_len(1, RANDOM_FILL_V1, 1), None);
    }

    /// Only a live registered browser workspace may use the browser output.
    /// This does not grant access to samples, recording or video surfaces.
    pub fn browser_audio_allowed(active: bool, workspace: Option<&str>, closed: bool) -> bool {
        active && !closed && workspace == Some("browser")
    }

    #[test]
    fn browser_audio_is_separate_from_general_workspace_access() {
        assert!(browser_audio_allowed(true, Some("browser"), false));
        assert!(!browser_audio_allowed(false, Some("browser"), false));
        assert!(!browser_audio_allowed(true, Some("browser"), true));
        for name in [None, Some("editor"), Some("video"), Some("terminal"), Some("browserX")] {
            assert!(!browser_audio_allowed(true, name, false));
        }
    }
    /// Length of one bounded audio buffer, after checking count and sample rate.
    pub const fn pcm_bytes(count: u64, rate: u64) -> Option<usize> {
        if count == 0 || count > 4096 || rate < 8000 || rate > 48000 {
            None
        } else {
            Some(count as usize * 2)
        }
    }
    /// Maximum number of bytes in either direction of a workspace message.
    pub const WORKSPACE_LIMIT: usize = 256 * 1024;

    #[test]
    fn bounded_rgb24_length_checks_dimensions_before_multiplying() {
        assert_eq!(frame_len(960, 720), Some(2_073_600));
        assert_eq!(frame_len(1, 1), Some(3));
        assert_eq!(frame_len(1280, 720), Some(2_764_800));
        for (w, h) in [(0, 1), (1, 0), (1281, 1), (1, 721), (u64::MAX, u64::MAX)] {
            assert_eq!(frame_len(w, h), None);
        }
    }
    /// Exact size of a supported RGB24 frame, in bytes.
    pub const fn frame_len(width: u64, height: u64) -> Option<usize> {
        rgb24_len(width, height, 1280, 720)
    }

    /// Maximum physical width of a browser workspace frame.
    pub const BROWSER_FRAME_WIDTH: u32 = 1920;
    /// Maximum physical height of a browser workspace frame.
    pub const BROWSER_FRAME_HEIGHT: u32 = 1080;

    /// Byte length of the single surface paired with a browser workspace reply.
    /// Call only after identifying the receiving workspace. Other media uses
    /// [`frame_len`] and retains its smaller bound.
    pub const fn browser_frame_len(width: u64, height: u64) -> Option<usize> {
        rgb24_len(width, height, BROWSER_FRAME_WIDTH, BROWSER_FRAME_HEIGHT)
    }

    const fn rgb24_len(width: u64, height: u64, max_w: u32, max_h: u32) -> Option<usize> {
        if width == 0 || height == 0 || width > max_w as u64 || height > max_h as u64 {
            None
        } else {
            Some((width * height * 3) as usize)
        }
    }

    #[test]
    fn browser_reply_surface_has_a_distinct_checked_budget() {
        assert_eq!(browser_frame_len(1920, 1080), Some(6_220_800));
        assert_eq!(browser_frame_len(1740, 1071), Some(5_590_620));
        assert_eq!(frame_len(1920, 1080), None);
        for (w, h) in [(0, 1), (1, 0), (1921, 1), (1, 1081), (u64::MAX, u64::MAX)] {
            assert_eq!(browser_frame_len(w, h), None);
        }
    }
}

/// Metadata written by [`nr::FS_STAT`] into a caller-provided block.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FileStat {
    /// Size of a regular file in bytes, or length of a symlink target;
    /// zero for a directory.
    pub size: u64,
    /// 0 = regular file, 1 = directory, 2 = symlink (only from
    /// [`nr::FS_LSTAT`]).
    pub kind: u32,
    /// Permission bits (for example 0o755); zero when the volume has none.
    pub mode: u32,
    /// Stored owner id (zero when the volume has no ownership model).
    pub uid: u32,
    /// Stored group id (zero when the volume has no ownership model).
    pub gid: u32,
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

/// Ceiling of the classic SDK application image inside the user load region
/// (`0x1000_0000 .. APP_IMAGE_LIMIT`): the SDK's bump heap starts exactly
/// here, so the kernel loader must reject any image segment crossing it
/// (an image that big would silently corrupt the application's own heap
/// statics).
///
/// Shared contract between `orbita-build` (linker base), the kernel image
/// loader and `orbita-sdk` (`RegionHeap::BASE`).
pub const APP_IMAGE_LIMIT: u64 = 0x1008_0000;

/// Fixed identity-mapped base for classic and extended applications.
pub const APP_BASE: u64 = 0x1000_0000;
/// End of the initial image and stack reservation. Private heap growth uses
/// a separate user range and never moves the original image.
pub const APP_END: u64 = APP_BASE + (16 << 20);
/// Earliest address for the zero-fill heap in Rust std executables.
pub const STD_HEAP_BASE: u64 = APP_BASE + (3 << 20);
/// Bytes reserved by the std linker for heap allocations and worker stacks.
pub const STD_HEAP_SIZE: u64 = 4 << 20;
/// Extended heap for the video decoder and browser. The last MiB is stack.
pub const LARGE_HEAP_SIZE: u64 = 12 << 20;

/// Highest possible image end. Preserve at least one MiB each for initial
/// allocation and the main user stack, even with a large static image.
pub const STD_IMAGE_LIMIT: u64 = APP_END - (2 << 20);

/// Identify an extended std heap segment by its address, permissions and geometry.
/// The kernel retains the original image limit for binaries without this segment.
pub fn is_std_heap(address: u64, file_size: u64, memory_size: u64, flags: u32) -> bool {
    const MIB: u64 = 1 << 20;
    if file_size != 0 || flags != 6 || address % MIB != 0 {
        return false;
    }
    (address == STD_HEAP_BASE && memory_size == STD_HEAP_SIZE)
        || ((STD_HEAP_BASE..=STD_IMAGE_LIMIT).contains(&address)
            && memory_size == APP_END - MIB - address)
}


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

/// Converts proleptic-Gregorian UTC calendar fields to Unix seconds
/// (seconds since 1970-01-01T00:00:00Z).
///
/// This is the shared encoding contract of [`nr::TIME_UNIX`]: the kernel
/// validates its CMOS RTC reading with this function before returning it,
/// and the SDK/Rust adapters decode the same count. Returns `None` for
/// impossible fields (month, day, hour, minute or second out of range, a day
/// that does not exist in that month, or a date before 1970).
///
/// ```
/// use orbita_abi::unix_seconds_from_utc;
/// assert_eq!(unix_seconds_from_utc(1970, 1, 1, 0, 0, 0), Some(0));
/// assert_eq!(unix_seconds_from_utc(2024, 2, 29, 12, 34, 56), Some(1_709_210_096));
/// assert_eq!(unix_seconds_from_utc(2023, 2, 29, 0, 0, 0), None);
/// ```
pub fn unix_seconds_from_utc(
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
) -> Option<u64> {
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap => 29,
        _ => 28,
    };
    if day == 0 || day > days_in_month {
        return None;
    }
    // Howard Hinnant's `days_from_civil`: days since 1970-01-01 in the
    // proleptic Gregorian calendar (era = 400-year cycle, March-based year).
    let y = year - i32::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (i32::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i32::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = i64::from(era) * 146_097 + i64::from(doe) - 719_468;
    let seconds = days * 86_400
        + i64::from(hour) * 3600
        + i64::from(minute) * 60
        + i64::from(second);
    u64::try_from(seconds).ok()
}

#[cfg(test)]
mod memory_tests {
    use super::buffer_fits;

    #[test]
    fn application_layout_matches_huge_pages_and_std_linker() {
        use super::*;
        let huge = 2 << 20;
        assert_eq!(APP_BASE % huge, 0);
        assert_eq!(APP_END - APP_BASE, 8 * huge);
        assert_eq!(APP_END - STD_HEAP_BASE - LARGE_HEAP_SIZE, 1 << 20);
        assert!(is_std_heap(STD_HEAP_BASE, 0, LARGE_HEAP_SIZE, 6));
        assert!(!is_std_heap(STD_HEAP_BASE, 0, LARGE_HEAP_SIZE + 1, 6));
        let script = include_str!("../../../sdk/rust-std/app.ld");
        assert!(script.contains("MAX(0x10300000, ALIGN(., 0x100000))"));
        assert!(script.contains("__orb_heap_position <= 0x10e00000"));
        assert!(script.contains("0x10f00000 - __orb_heap_position"));
        assert!(is_std_heap(0x1030_0000, 0, 0x400000, 6));
    }

    #[test]
    fn variable_std_images_keep_a_stack_and_an_initial_heap() {
        use super::*;
        let mib = 1 << 20;
        for megabytes in 3..=14 {
            let start = APP_BASE + mib * megabytes;
            let size = (15 - megabytes) * mib;
            assert!(is_std_heap(start, 0, size, 6));
            assert!(!is_std_heap(start + 1, 0, size - 1, 6));
            assert!(!is_std_heap(start, 1, size, 6));
            assert!(!is_std_heap(start, 0, size + 1, 6));
            assert!(!is_std_heap(start, 0, size, 7));
        }
        assert!(!is_std_heap(APP_END - mib, 0, 0, 6));
        assert!(!is_std_heap(APP_END, 0, u64::MAX, 6));
        assert!(!is_std_heap(u64::MAX, 0, 1, 6));
    }

    #[test]
    fn only_an_exact_zero_fill_rw_segment_selects_the_extended_profile() {
        use super::*;
        assert!(!is_std_heap(APP_IMAGE_LIMIT, 0, STD_HEAP_SIZE, 6));
        assert!(!is_std_heap(STD_HEAP_BASE, 1, STD_HEAP_SIZE, 6));
        assert!(!is_std_heap(STD_HEAP_BASE, 0, STD_HEAP_SIZE - 1, 6));
        assert!(!is_std_heap(STD_HEAP_BASE, 0, STD_HEAP_SIZE, 7));
    }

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
        assert_eq!(core::mem::size_of::<FileStat>(), 24);
        assert_eq!(FILE_STAT_SIZE, 24);
        assert_eq!(core::mem::offset_of!(FileStat, kind), 8);
        assert_eq!(core::mem::offset_of!(FileStat, mode), 12);
        assert_eq!(core::mem::offset_of!(FileStat, uid), 16);
        assert_eq!(core::mem::offset_of!(FileStat, gid), 20);
        assert_eq!(FileStat::default(),
                   FileStat { size: 0, kind: 0, mode: 0, uid: 0, gid: 0 });
    }
}

#[cfg(test)]
mod clock_tests {
    use super::unix_seconds_from_utc;

    #[test]
    fn known_utc_instants_match_unix_seconds() {
        assert_eq!(unix_seconds_from_utc(1970, 1, 1, 0, 0, 0), Some(0));
        assert_eq!(unix_seconds_from_utc(1970, 1, 1, 0, 0, 1), Some(1));
        // Y2K and the first leap day of this century.
        assert_eq!(unix_seconds_from_utc(2000, 1, 1, 0, 0, 0), Some(946_684_800));
        assert_eq!(unix_seconds_from_utc(2000, 3, 1, 0, 0, 0), Some(951_868_800));
        assert_eq!(unix_seconds_from_utc(2024, 2, 29, 12, 34, 56), Some(1_709_210_096));
        // End of a normal year, one second before the next epoch year.
        assert_eq!(unix_seconds_from_utc(2023, 12, 31, 23, 59, 59), Some(1_704_067_199));
    }

    #[test]
    fn leap_year_rules_follow_the_gregorian_calendar() {
        assert!(unix_seconds_from_utc(2024, 2, 29, 0, 0, 0).is_some());
        assert!(unix_seconds_from_utc(2000, 2, 29, 0, 0, 0).is_some());
        // 1900 is not a leap year; the date is also before the epoch.
        assert_eq!(unix_seconds_from_utc(1900, 2, 29, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2023, 2, 29, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 2, 30, 0, 0, 0), None);
    }

    #[test]
    fn impossible_fields_and_pre_epoch_dates_are_rejected() {
        assert_eq!(unix_seconds_from_utc(2024, 0, 1, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 13, 1, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 1, 0, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 1, 32, 0, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 1, 1, 24, 0, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 1, 1, 0, 60, 0), None);
        assert_eq!(unix_seconds_from_utc(2024, 1, 1, 0, 0, 60), None);
        assert_eq!(unix_seconds_from_utc(1969, 12, 31, 23, 59, 59), None);
    }
}
