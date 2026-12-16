//! Kernel-side implementation of the Orbita application ABI
//! ([`orbita_abi::OrbAbi`]) and the native ELF loader/exec path.
//!
//! An installed application is an ORBEXEC container whose payload is a
//! statically linked ELF64 x86-64 executable built against `orbita-sdk`.
//! `exec_native`:
//!
//! 1. installs the ABI globals (filesystem pointer, stdout buffer, info
//!    strings) for the duration of the run,
//! 2. parses and loads the ELF program headers (identity-mapped ring-0
//!    execution — hardware paging/user mode is a roadmap milestone),
//! 3. calls `orb_main(&ABI_TABLE)` and returns the exit code plus the
//!    captured stdout lines.

use core::alloc::Layout;
use core::num::NonZeroU32;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU16, Ordering};
use core::time::Duration;

use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

use orbita_abi::{AbiStatus, AbiStr, OrbAbi, ABI_VERSION};
use orbita_fs::{
    AccessRequest, AclEntry, FsError, MemoryVolume, ProcessFiles, ReadDescriptorError,
    CAP_DAC_OVERRIDE,
};
use orbita_process::native_lifetime::ExecutionGate;
use orbita_process::native_stdin::{FiniteStdin, LaunchStdin, MAX_FINITE_STDIN, ReadStep, Route};
use orbita_mm::paging::FrameMemory as _;
use orbita_process::startup::{ChildIo, Startup, LAUNCH_MAX, SECTION_MAX};
use orbita_std::format;

/// Disable the firmware's NX policy: UEFI maps loader-data pages (where
/// native applications are loaded) as non-executable. After
/// `ExitBootServices` the kernel owns the machine; clearing `EFER.NXE`
/// makes the whole identity map executable, which v1 ring-0 applications
/// rely on. User-mode processes (roadmap) restore per-range protection.
pub(crate) fn disable_nx() {
    const EFER_MSR: u32 = 0xC000_0080;
    const EFER_NXE: u64 = 1 << 11;
    // SAFETY: single WRMSR on the current CPU with interrupts off.
    unsafe {
        let efer = orbita_arch_x86_64::msr::read(EFER_MSR);
        if efer & EFER_NXE != 0 {
            orbita_arch_x86_64::msr::write(EFER_MSR, efer & !EFER_NXE);
        }
    }
}

/// Fixed load base for native applications — must match the orbita-build
/// linker script (`apps` are statically linked here, identity-mapped).
pub(crate) const APP_LOAD_BASE: u64 = orbita_abi::APP_BASE;
static APP_RESERVED: AtomicBool = AtomicBool::new(false);

/// Publish the UEFI reservation before any legacy or ring-3 application runs.
pub(crate) fn set_app_region_reserved(reserved: bool) {
    APP_RESERVED.store(reserved, Ordering::Release);
}

/// OS summary line reported through `os_info` (boot init).
pub(crate) fn set_os_summary(summary: String) {
    *OS_INFO.lock() = summary;
}

// --- ABI globals (valid for the duration of one application run) ----------

static ABI_FS: AtomicPtr<MemoryVolume> = AtomicPtr::new(ptr::null_mut());
pub(crate) static READ_DESCRIPTORS: Mutex<ProcessFiles> = Mutex::new(ProcessFiles::new());
static STARTUP: Mutex<Option<orbita_process::startup::Startup>> = Mutex::new(None);

/// Clone of the live `Startup` (pid/uid/cwd/capabilities) for the scheduler.
pub(crate) fn current_startup() -> Option<Startup> {
    STARTUP.lock().clone()
}

/// Installs the `Startup` of the process that is about to run.
pub(crate) fn install_startup(startup: Startup) {
    *STARTUP.lock() = Some(startup);
}

/// Move the live identity and cwd between slots without allocating in IRQ context.
pub(crate) fn exchange_startup(next: Startup) -> Option<Startup> {
    STARTUP.lock().replace(next)
}

/// Output policies of currently nested synchronous launches, outermost first.
static CHILD_IO: Mutex<Vec<ChildIo>> = Mutex::new(Vec::new());
// Bound to the root execution gate, not a shared terminal queue.
enum RootStdin {
    Closed,
    Finite(LaunchStdin),
}

impl RootStdin {
    fn route(input: Option<&mut Self>, caller: Option<NonZeroU32>, child_closed: bool) -> Route<'_> {
        match input {
            Some(Self::Closed) => Route::Closed,
            Some(Self::Finite(source)) => LaunchStdin::route(Some(source), caller, child_closed),
            None => LaunchStdin::route(None, caller, child_closed),
        }
    }
}

static ROOT_STDIN: Mutex<Option<RootStdin>> = Mutex::new(None);
// Existing Rust PAL already interprets the explicit closed-stdin status as EOF.
const STDIN_CLOSED: i64 = -9;

struct RootStdinGuard;
impl Drop for RootStdinGuard {
    fn drop(&mut self) {
        let owned = ROOT_STDIN.lock().take();
        drop(owned);
    }
}

fn stdin_caller() -> Option<NonZeroU32> {
    STARTUP.lock().as_ref().and_then(|startup| NonZeroU32::new(startup.pid))
}

/// Captured stdout/stderr of the most recent child.
static CHILD_OUTPUT: Mutex<Option<(Vec<u8>, Vec<u8>)>> = Mutex::new(None);
/// Locks remain visible while a parent is suspended inside spawn.
static FILE_LOCKS: Mutex<orbita_process::locks::PathLocks> =
    Mutex::new(orbita_process::locks::PathLocks::new());

/// Decoded console input for the running application.
struct ConsoleInput {
    shift: bool,
    caps: bool,
    extended: bool,
    bytes: [u8; 128],
    head: usize,
    tail: usize,
}

impl ConsoleInput {
    const fn new() -> Self {
        Self { shift: false, caps: false, extended: false, bytes: [0; 128], head: 0, tail: 0 }
    }

    fn clear(&mut self) {
        self.shift = false;
        self.caps = false;
        self.extended = false;
        self.head = 0;
        self.tail = 0;
    }

    fn len(&self) -> usize {
        (self.tail + self.bytes.len() - self.head) % self.bytes.len()
    }

    fn push(&mut self, byte: u8) {
        let next = (self.tail + 1) % self.bytes.len();
        if next == self.head {
            self.head = (self.head + 1) % self.bytes.len();
        }
        self.bytes[self.tail] = byte;
        self.tail = next;
    }

    fn pop(&mut self) -> Option<u8> {
        if self.head == self.tail {
            return None;
        }
        let byte = self.bytes[self.head];
        self.head = (self.head + 1) % self.bytes.len();
        Some(byte)
    }

    /// One Set-1 scancode: shift/caps state, then the ASCII byte.
    fn feed(&mut self, scancode: u8) {
        if scancode == 0xE0 {
            self.extended = true;
            return;
        }
        if self.extended {
            self.extended = false;
            return;
        }
        let released = scancode & 0x80 != 0;
        let code = scancode & 0x7F;
        match code {
            0x2A | 0x36 => {
                self.shift = !released;
                return;
            }
            0x3A if !released => {
                self.caps = !self.caps;
                return;
            }
            _ => {}
        }
        if released {
            return;
        }
        match code {
            0x1C => self.push(b'\n'),
            0x0E => self.push(0x08),
            0x39 => self.push(b' '),
            _ => {
                if let Some(mut character) = crate::console::map_scancode_set1(code, self.shift) {
                    if self.caps && character.is_ascii_alphabetic() {
                        character = character.to_ascii_lowercase();
                        if self.shift {
                            character = character.to_ascii_uppercase();
                        }
                    }
                    if character.is_ascii() {
                        self.push(character as u8);
                    }
                }
            }
        }
    }
}

static CONSOLE_INPUT: Mutex<ConsoleInput> = Mutex::new(ConsoleInput::new());

/// Moves pending PS/2 scancodes into the application input queue.
fn drain_console_input() {
    let mut state = CONSOLE_INPUT.lock();
    for _ in 0..64 {
        let Some(scancode) = orbita_hw::poll_ps2_data() else { break };
        state.feed(scancode);
    }
}
struct StartupGuard;
impl Drop for StartupGuard {
    fn drop(&mut self) {
        if let Some(startup) = STARTUP.lock().take() {
            FILE_LOCKS.lock().release_all(startup.pid);
        }
    }
}
static STDOUT: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OS_INFO: Mutex<String> = Mutex::new(String::new());
static NET_INFO: Mutex<String> = Mutex::new(String::new());

fn abi_fs() -> Option<&'static mut MemoryVolume> {
    let raw = ABI_FS.load(Ordering::Relaxed) as *mut MemoryVolume;
    if raw.is_null() {
        None
    } else {
        // SAFETY: the pointer is installed by `exec_native` and removed
        // before it returns; the kernel is single-threaded during runs.
        Some(unsafe { &mut *raw })
    }
}

fn status_of(result: Result<(), orbita_fs::FsError>) -> i32 {
    match result {
        Ok(()) => AbiStatus::Ok as i32,
        Err(_) => AbiStatus::IoError as i32,
    }
}

extern "sysv64" fn abi_stdout_write(line: AbiStr) {
    let text = unsafe { line.as_str() };
    // Mirror to the serial console immediately (plain write — no format
    // machinery on the application stack); the terminal sees the drained
    // buffer after the application exits.
    orbita_platform::log_line_fmt(format_args!("[app] {text}"));
    STDOUT.lock().push(String::from(text));
}

extern "sysv64" fn abi_fs_read(path: AbiStr, buf: *mut u8, cap: usize, out_len: *mut usize) -> i32 {
    let Some(fs) = abi_fs() else {
        return AbiStatus::Unsupported as i32;
    };
    let path = unsafe { path.as_str() };
    match fs.read_file_path(path) {
        Ok(bytes) => {
            unsafe { *out_len = bytes.len() };
            if bytes.len() > cap {
                return AbiStatus::BufferTooSmall as i32;
            }
            // SAFETY: caller-provided buffer of `cap` bytes.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) };
            AbiStatus::Ok as i32
        }
        Err(_) => {
            unsafe { *out_len = 0 };
            AbiStatus::NotFound as i32
        }
    }
}

extern "sysv64" fn abi_fs_write(path: AbiStr, data: AbiStr) -> i32 {
    let Some(fs) = abi_fs() else {
        return AbiStatus::Unsupported as i32;
    };
    let path = unsafe { path.as_str() };
    let data = unsafe { data.as_str() };
    status_of(fs.replace_file_path(path, data.as_bytes()))
}

extern "sysv64" fn abi_fs_list(path: AbiStr, buf: *mut u8, cap: usize, out_len: *mut usize) -> i32 {
    let Some(fs) = abi_fs() else {
        return AbiStatus::Unsupported as i32;
    };
    let path = unsafe { path.as_str() };
    match fs.list_path(path) {
        Ok(listing) => {
            let mut text = String::new();
            for entry in listing.entries {
                text.push_str(&entry.name);
                if entry.metadata.is_directory() {
                    text.push('/');
                }
                text.push('\n');
            }
            unsafe { *out_len = text.len() };
            if text.len() > cap {
                return AbiStatus::BufferTooSmall as i32;
            }
            // SAFETY: caller-provided buffer of `cap` bytes.
            unsafe { ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
            AbiStatus::Ok as i32
        }
        Err(_) => {
            unsafe { *out_len = 0 };
            AbiStatus::NotFound as i32
        }
    }
}

extern "sysv64" fn abi_fs_delete(path: AbiStr) -> i32 {
    let Some(fs) = abi_fs() else {
        return AbiStatus::Unsupported as i32;
    };
    let path = unsafe { path.as_str() };
    status_of(fs.remove_path(path))
}

extern "sysv64" fn abi_mem_alloc(size: usize, align: usize) -> *mut u8 {
    orbita_platform::log_line_fmt(format_args!("abi mem_alloc size={size} align={align}"));
    let Ok(layout) = Layout::from_size_align(size.max(1), align.max(1)) else {
        return ptr::null_mut();
    };
    // SAFETY: the kernel global allocator backs this.
    unsafe { alloc::alloc::alloc(layout) }
}

extern "sysv64" fn abi_mem_free(block: *mut u8, size: usize, align: usize) {
    if block.is_null() {
        return;
    }
    let Ok(layout) = Layout::from_size_align(size.max(1), align.max(1)) else {
        return;
    };
    // SAFETY: paired with `abi_mem_alloc` on the same layout.
    unsafe { alloc::alloc::dealloc(block, layout) }
}

extern "sysv64" fn abi_time_ms() -> u64 {
    (crate::gui::now_s() * 1000.0) as u64
}

/// Monotonic millisecond clock shared with timer/alarm accounting.
pub(crate) fn monotonic_ms() -> u64 {
    abi_time_ms()
}

extern "sysv64" fn abi_os_info(buf: *mut u8, cap: usize, out_len: *mut usize) -> i32 {
    let text = OS_INFO.lock().clone();
    unsafe { *out_len = text.len() };
    if text.len() > cap {
        return AbiStatus::BufferTooSmall as i32;
    }
    // SAFETY: caller-provided buffer of `cap` bytes.
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
    AbiStatus::Ok as i32
}

extern "sysv64" fn abi_net_interfaces(buf: *mut u8, cap: usize, out_len: *mut usize) -> i32 {
    let text = NET_INFO.lock().clone();
    unsafe { *out_len = text.len() };
    if text.len() > cap {
        return AbiStatus::BufferTooSmall as i32;
    }
    // SAFETY: caller-provided buffer of `cap` bytes.
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
    AbiStatus::Ok as i32
}

/// The kernel's ABI table instance handed to every application.
pub(crate) static ABI_TABLE: OrbAbi = OrbAbi {
    abi_version: ABI_VERSION,
    stdout_write: abi_stdout_write,
    fs_read: abi_fs_read,
    fs_write: abi_fs_write,
    fs_list: abi_fs_list,
    fs_delete: abi_fs_delete,
    mem_alloc: abi_mem_alloc,
    mem_free: abi_mem_free,
    time_ms: abi_time_ms,
    os_info: abi_os_info,
    net_interfaces: abi_net_interfaces,
    report_exit: abi_report_exit,
};

// --- ELF64 loader ----------------------------------------------------------

const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];
const ET_EXEC: u16 = 2;
const EM_X86_64: u16 = 0x3E;
const PT_LOAD: u32 = 1;

/// Errors from [`load_elf`].
#[derive(Debug)]
pub(crate) enum LoadError {
    NoReservation,
    UnsupportedExec,
    NotElf,
    UnsupportedElf,
    NoEntry,
    /// Entry point outside the app load region.
    EntryOutOfRange,
    /// A PT_LOAD segment outside the app region / past the SDK heap base
    /// (the loader must never write outside the reserved region).
    SegmentOutOfRange,
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]])
}

fn u64_at(data: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..offset + 8]);
    u64::from_le_bytes(bytes)
}

/// Loads a statically linked ELF64 executable at its link-time addresses
/// (identity mapping) and returns the entry point.
///
/// v1 constraint: applications are linked at `0x1000_0000` (orbita-build
/// default) which stays clear of the kernel image and its heap.
pub(crate) fn load_elf(image: &[u8]) -> Result<u64, LoadError> {
    load_elf_image(image, false)
}

fn load_elf_image(image: &[u8], replace: bool) -> Result<u64, LoadError> {
    if !APP_RESERVED.load(Ordering::Acquire) {
        return Err(LoadError::NoReservation);
    }
    if image.len() < 64 || image[..4] != ELF_MAGIC {
        return Err(LoadError::NotElf);
    }
    if image[4] != 2 || image[5] != 1 {
        return Err(LoadError::UnsupportedElf); // 64-bit little-endian only
    }
    let e_type = u16_at(image, 16);
    let e_machine = u16_at(image, 18);
    if e_type != ET_EXEC || e_machine != EM_X86_64 {
        return Err(LoadError::UnsupportedElf);
    }
    let entry = u64_at(image, 24);
    let phoff = u64_at(image, 32) as usize;
    let phentsize = u16_at(image, 54) as usize;
    let phnum = u16_at(image, 56) as usize;
    if entry == 0 {
        return Err(LoadError::NoEntry);
    }
    if phentsize < 56 || phnum == 0 {
        return Err(LoadError::UnsupportedElf);
    }
    let table = image.get(phoff..).and_then(|tail| tail.get(..phnum * phentsize))
        .ok_or(LoadError::UnsupportedElf)?;
    let segments = table.chunks_exact(phentsize).filter(|ph| u32_at(ph, 0) == PT_LOAD);
    let is_heap = |ph: &[u8]| orbita_abi::is_std_heap(
        u64_at(ph, 24), u64_at(ph, 32), u64_at(ph, 40), u32_at(ph, 4),
    );
    let limit = if segments.clone().any(is_heap) {
        orbita_abi::STD_HEAP_BASE
    } else {
        orbita_abi::APP_IMAGE_LIMIT
    };
    if !(APP_LOAD_BASE..limit).contains(&entry) {
        return Err(LoadError::EntryOutOfRange);
    }

    // Check the whole layout before touching the previous application image.
    for ph in segments.clone() {
        let offset = u64_at(ph, 8);
        let address = u64_at(ph, 24);
        let file_size = u64_at(ph, 32);
        let memory_size = u64_at(ph, 40);
        if file_size > memory_size
            || offset.checked_add(file_size).is_none_or(|end| end > image.len() as u64)
        {
            return Err(LoadError::UnsupportedElf);
        }
        if !is_heap(ph) && !orbita_abi::buffer_fits(APP_LOAD_BASE..limit, address, memory_size) {
            return Err(LoadError::SegmentOutOfRange);
        }
    }
    if replace {
        crate::scheduler::reset_image().map_err(|error| match error {
            AbiStatus::Unsupported => LoadError::UnsupportedExec,
            _ => LoadError::NoReservation,
        })?;
    }
    for ph in segments {
        let p_offset = u64_at(ph, 8) as usize;
        let p_paddr = u64_at(ph, 24);
        let p_filesz = u64_at(ph, 32);
        let p_memsz = u64_at(ph, 40);
        // SAFETY: APP is mapped in the active CR3. Destination addresses are
        // validated against the reserved region above.
        unsafe {
            ptr::copy_nonoverlapping(
                image.as_ptr().add(p_offset),
                p_paddr as *mut u8,
                p_filesz as usize,
            );
            // Zero the .bss tail beyond the file image.
            ptr::write_bytes(
                (p_paddr + p_filesz) as *mut u8,
                0,
                (p_memsz - p_filesz) as usize,
            );
        }
    }
    Ok(entry)
}

/// Protects the single shared load region and ABI state from overlapping runs.
static NATIVE_EXECUTIONS: ExecutionGate = ExecutionGate::new();

/// Execution result of a native application.
pub(crate) struct NativeRun {
    pub code: i32,
    pub stdout: Vec<String>,
}

/// Runs one ORBEXEC payload (ELF64) with the ABI installed.
///
/// `ring3 = true` executes the application as a user process: the ELF
/// entry is reached via `iretq` (CS RPL 3) with a user stack inside the
/// app region, and the EXIT syscall unwinds back with the exit code.
/// Requires the app region to be USER-mapped (kernel tables + stage-A
/// portion 6 remap). A kernel lifetime guard protects the shared load region
/// from before ELF parsing through normal or fault exit and global cleanup.
/// Runs a child package to completion inside the parent's syscall.
///
/// The parent's user image, ABI globals, descriptor table and ring-3 resume
/// state are saved around the child. The child executes on a private kernel
/// stack, so syscalls it makes cannot overwrite the parent's kernel frames.
fn run_nested_child(
    fs: &mut MemoryVolume,
    payload: &[u8],
    startup: Startup,
    io: ChildIo,
) -> Result<i32, String> {
    let _ = fs;
    // SAFETY: the region is mapped for the running address space.
    let image = unsafe {
        core::slice::from_raw_parts(
            crate::paging_setup::APP_REGION_BASE as *const u8,
            crate::paging_setup::APP_REGION_SIZE,
        )
    }
    .to_vec();
    let child_pid = startup.pid;
    let saved_startup = STARTUP.lock().take();
    let saved_exit = REPORTED_EXIT.load(Ordering::Relaxed);
    let saved_user_rsp = orbita_arch_x86_64::syscall::syscall_user_rsp();
    let saved_descriptors = core::mem::replace(&mut *READ_DESCRIPTORS.lock(), ProcessFiles::new());
    *CHILD_OUTPUT.lock() = None;
    CHILD_IO.lock().push(io);

    const CHILD_STACK: usize = 64 * 1024;
    let layout = Layout::from_size_align(CHILD_STACK, 16).expect("child stack layout");
    // SAFETY: kernel global allocator backs the private child stack.
    let child_stack = unsafe { alloc::alloc::alloc(layout) };
    let result = if child_stack.is_null() {
        Err(String::from("spawn: no child kernel stack"))
    } else {
        let child_top = unsafe { child_stack.add(CHILD_STACK) } as u64;
        let result = (|| -> Result<i32, String> {
            let entry = load_elf(payload)
                .map_err(|err| format!("spawn: elf loader rejected image ({err:?})"))?;
            *STARTUP.lock() = Some(startup);
            REPORTED_EXIT.store(NO_EXIT, Ordering::Relaxed);
            // The parent's timer handler points into the image the child
            // replaces, so delivery must pause for the nested run.
            let timer = orbita_arch_x86_64::user_timer::suspend();
            crate::scheduler::suspend(saved_startup.as_ref().map_or(0, |start| start.pid));
            let previous_top = orbita_arch_x86_64::syscall::set_kernel_stack_top(child_top);
            // SAFETY: the ELF is loaded into the USER-mapped region, the stack
            // top stays inside it, and the child's syscalls use its own stack.
            let _code = unsafe {
                orbita_arch_x86_64::syscall::enter_ring3(entry, USER_STACK_TOP)
            };
            orbita_arch_x86_64::syscall::set_kernel_stack_top(previous_top);
            crate::scheduler::resume();
            orbita_arch_x86_64::user_timer::restore(timer);
            let code = REPORTED_EXIT.load(Ordering::Relaxed);
            if code == NO_EXIT {
                return Err(String::from("spawn: child did not report an exit code"));
            }
            Ok(code as i32)
        })();
        // SAFETY: the parent image was saved above and restored below.
        unsafe {
            ptr::copy_nonoverlapping(
                image.as_ptr(),
                crate::paging_setup::APP_REGION_BASE as *mut u8,
                image.len(),
            );
        }
        // SAFETY: paired with the allocation above.
        unsafe { alloc::alloc::dealloc(child_stack, layout) };
        result
    };
    FILE_LOCKS.lock().release_all(child_pid);
    *STARTUP.lock() = saved_startup;
    let [stdout, stderr] = CHILD_IO.lock().pop().expect("paired child launch").buffers;
    *CHILD_OUTPUT.lock() = Some((stdout, stderr));
    REPORTED_EXIT.store(saved_exit, Ordering::Relaxed);
    orbita_arch_x86_64::syscall::set_syscall_user_rsp(saved_user_rsp);
    *READ_DESCRIPTORS.lock() = saved_descriptors;
    result
}

enum NativeInput<'a> {
    Console,
    Closed,
    Finite(&'a [u8]),
}

/// Boot autorun cannot wait for a desktop console that is not running yet.
pub(crate) fn exec_native_boot(
    fs: &mut MemoryVolume,
    net_info: String,
    payload: &[u8],
    ring3: bool,
    startup: Startup,
) -> Result<NativeRun, String> {
    exec_native_with_source(fs, net_info, payload, ring3, startup, NativeInput::Closed)
}

/// A shell launch may own finite stdin; None uses the interactive console.
pub(crate) fn exec_native_with_input(
    fs: &mut MemoryVolume,
    net_info: String,
    payload: &[u8],
    ring3: bool,
    startup: Startup,
    input: Option<&[u8]>,
) -> Result<NativeRun, String> {
    let input = input.map_or(NativeInput::Console, NativeInput::Finite);
    exec_native_with_source(fs, net_info, payload, ring3, startup, input)
}

fn exec_native_with_source(
    fs: &mut MemoryVolume,
    net_info: String,
    payload: &[u8],
    ring3: bool,
    startup: Startup,
    input: NativeInput<'_>,
) -> Result<NativeRun, String> {
    let execution = NATIVE_EXECUTIONS.begin()
        .map_err(|err| format!("run: native execution slot unavailable ({err:?})"))?;
    let owned_stdin = match input {
        NativeInput::Console => None,
        NativeInput::Closed => Some(RootStdin::Closed),
        NativeInput::Finite(input) => {
            if !ring3 || input.len() > MAX_FINITE_STDIN {
                return Err(String::from("run: finite stdin requires ring 3 and at most 64 KiB"));
            }
            let owner = NonZeroU32::new(startup.pid)
                .ok_or_else(|| String::from("run: missing stdin owner"))?;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(input.len())
                .map_err(|_| String::from("run: cannot allocate finite stdin"))?;
            bytes.extend_from_slice(input);
            let source = FiniteStdin::new(bytes)
                .map_err(|_| String::from("run: finite stdin exceeds 64 KiB"))?;
            Some(RootStdin::Finite(LaunchStdin::new(owner, source)))
        }
    };
    CONSOLE_INPUT.lock().clear();
    *CHILD_OUTPUT.lock() = None;
    let entry = load_elf(payload).map_err(|err| format!("run: elf loader rejected image ({err:?})"))?;

    // The execution gate is held until after this guard and STARTUP unwind.
    let _stdin_guard = owned_stdin.map(|input| {
        *ROOT_STDIN.lock() = Some(input);
        RootStdinGuard
    });

    let process_id = startup.pid;
    let scheduler_startup = startup.clone();
    *STARTUP.lock() = Some(startup);
    let _startup_guard = StartupGuard;
    ABI_FS.store(fs as *mut MemoryVolume, Ordering::Relaxed);
    *NET_INFO.lock() = net_info;
    STDOUT.lock().clear();
    REPORTED_EXIT.store(NO_EXIT, Ordering::Relaxed);

    if ring3 {
        if !crate::paging_setup::app_region_is_user() {
            ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
            return Err(String::from("run: ring3 exec needs the user address space"));
        }
        // Per-process address space (stage A, roadmap A.2/A.3): run under
        // the user CR3 — the app sees only its USER region; restore the
        // kernel CR3 on exit/kill.
        READ_DESCRIPTORS.lock().clear();
        if cfg!(feature = "native-lifecycle-trace") {
            orbita_std::println!("Orbita OS: native lifetime enter={} ring3", execution.id().get());
        }
        crate::paging_setup::enter_user_address_space();
        RING3_EXEC.store(true, Ordering::Relaxed);
        if let Some(pml4) = crate::paging_setup::current_user_pml4() {
            crate::scheduler::begin_root(pml4, entry, USER_STACK_TOP, scheduler_startup);
        }
        // SAFETY: the ELF was loaded into the USER-mapped region; the
        // stack top stays inside it; the EXIT syscall (or a user-mode CPU
        // fault — process kill, roadmap A.7) resumes this frame.
        let code = unsafe {
            orbita_arch_x86_64::syscall::enter_ring3(entry, USER_STACK_TOP)
        };
        orbita_arch_x86_64::user_timer::stop();
        RING3_EXEC.store(false, Ordering::Relaxed);
        crate::paging_setup::restore_kernel_address_space();
        crate::scheduler::end_root();
        // The same return path handles explicit exit and a killed guest.
        READ_DESCRIPTORS.lock().clear();
        if cfg!(feature = "native-lifecycle-trace") {
            orbita_std::println!("Orbita OS: native lifetime leave={} ring3", execution.id().get());
        }
        if code == orbita_arch_x86_64::syscall::FAULT_KILL_SENTINEL {
            // User-mode fault killed the process: conventional
            // "killed by signal 11" exit code, the kernel continues.
            REPORTED_EXIT.store(139, Ordering::Relaxed);
        }
        if REPORTED_EXIT.load(Ordering::Relaxed) == NO_EXIT {
            ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
            return Err(String::from("run: ring3 process did not exit cleanly"));
        }
        let code = REPORTED_EXIT.load(Ordering::Relaxed);
        ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        pipes_close_owner(process_id);
        children_forget(process_id);
        let lines = STDOUT.lock().drain(..).collect();
        return Ok(NativeRun { code: code as i32, stdout: lines });
    }

    // Ring-0 path: applications run on a dedicated kernel-heap stack (the
    // boot UEFI stack is small and already deep at this point).
    const APP_STACK_SIZE: usize = 256 * 1024;
    let stack_layout =
        Layout::from_size_align(APP_STACK_SIZE, 16).expect("app stack layout");
    // SAFETY: kernel global allocator backs the stack.
    let stack = unsafe { alloc::alloc::alloc(stack_layout) };
    if stack.is_null() {
        ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        return Err(String::from("run: cannot allocate app stack"));
    }
    let stack_top = unsafe { stack.add(APP_STACK_SIZE) };

    // SAFETY: the entry point is the ELF's `orb_main` with the C ABI
    // signature `fn(*const OrbAbi) -> i32`; segments were loaded above.
    // The call switches RSP to the fresh stack and restores it after.
    // Syscalls from this CPL0 execution must return via IRETQ (SYSRET
    // would demote the app to ring 3 on kernel pages).
    orbita_arch_x86_64::syscall::set_ring0_syscalls(true);
    let _rax_code: i32 = unsafe { call_with_stack(entry, &ABI_TABLE, stack_top as u64) };
    orbita_arch_x86_64::syscall::set_ring0_syscalls(false);
    let code = REPORTED_EXIT.load(Ordering::Relaxed);
    if code == NO_EXIT {
        unsafe { alloc::alloc::dealloc(stack, stack_layout) };
        ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        return Err(String::from("run: application did not report an exit code"));
    }

    // SAFETY: paired with the allocation above.
    unsafe { alloc::alloc::dealloc(stack, stack_layout) };

    ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
    pipes_close_owner(process_id);
    children_forget(process_id);
    let lines = STDOUT.lock().drain(..).collect();
    Ok(NativeRun { code: code as i32, stdout: lines })
}

/// Calls `entry(arg)` on a fresh stack, restoring the original RSP after.
///
/// # Safety
/// `entry` must be a valid `extern "C" fn(*const OrbAbi) -> i32`; `stack_top`
/// must point to the top of a writable, 16-byte-aligned stack region that
/// stays alive for the whole call.
#[unsafe(naked)]
unsafe extern "C" fn call_with_stack(entry: u64, arg: *const OrbAbi, stack_top: u64) -> i32 {
    // Win64 ABI (x86_64-unknown-uefi): rcx = entry, rdx = arg, r8 = stack_top.
    core::arch::naked_asm!(
        // Bridge the Win64 (kernel) ↔ SysV (application) calling
        // conventions: rdi/rsi are callee-saved in Win64 but volatile in
        // SysV, so the application may clobber them — save them across
        // the call or the kernel resumes with garbage registers.
        "push rbx",
        "push rdi",
        "push rsi",
        "mov rbx, rsp",
        "mov r11, rcx",       // entry address (Win64 arg 1)
        "mov rsp, r8",        // switch stacks (Win64 arg 3)
        "and rsp, -16",       // ABI stack alignment
        "mov rdi, rdx",       // the ABI table — SysV first parameter
        "call r11",           // orb_main(table)
        "mov rsp, rbx",       // restore the kernel stack
        "pop rsi",
        "pop rdi",
        "pop rbx",
        "ret",
    )
}

// All i32 values, including i32::MIN, are valid process exit codes.
const NO_EXIT: i64 = i64::MIN;
static REPORTED_EXIT: AtomicI64 = AtomicI64::new(NO_EXIT);

extern "sysv64" fn abi_report_exit(code: i32) {
    REPORTED_EXIT.store(i64::from(code), Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// ABI v2: syscall transport (stage A, roadmap A.5/A.6).
//
// `syscall_entry` is registered as the gate dispatcher at boot. Ring-0
// exec (autoruns before the CR3 switch) and ring-3 exec (user processes)
// share it: the only difference is that EXIT terminates ring 3 via the
// saved-context unwind while ring 0 merely records the code.
// ---------------------------------------------------------------------------

/// True while an application executes in ring 3 (EXIT unwinds instead of
/// returning).
static RING3_EXEC: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The kernel network stack (installed once at boot; kernel_main never
/// returns so the pointer stays valid — same lifetime model as ABI_FS).
static NET_STACK: core::sync::atomic::AtomicPtr<orbita_net::NetworkStack> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

/// Services the stack between socket polls (accept/echo on listeners).
/// Registered by kernel_main; called by every socket syscall so a
/// loopback peer makes progress even without the main loop running.
pub(crate) static TCP_SERVICE: core::sync::atomic::AtomicPtr<()> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

/// Transmits one Ethernet frame from the syscall context. Registered by
/// kernel_main with access to the live NIC; empty until then.
static NET_TRANSMIT: core::sync::atomic::AtomicPtr<()> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

pub(crate) fn install_net_transmit(send: fn(&[u8])) {
    NET_TRANSMIT.store(send as *mut (), Ordering::Relaxed);
}

/// Polls received frames into the stack from the syscall context.
static NET_POLL: core::sync::atomic::AtomicPtr<()> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

pub(crate) fn install_net_poll(poll: fn(&mut orbita_net::NetworkStack)) {
    NET_POLL.store(poll as *mut (), Ordering::Relaxed);
}

/// Installs the network stack for socket syscalls (boot init).
pub(crate) fn install_net_stack(stack: &mut orbita_net::NetworkStack) {
    NET_STACK.store(stack as *mut _ as *mut _, Ordering::Relaxed);
}

fn net_stack() -> Option<&'static mut orbita_net::NetworkStack> {
    let raw = NET_STACK.load(Ordering::Relaxed);
    if raw.is_null() {
        return None;
    }
    // SAFETY: installed at boot and alive for the whole kernel lifetime.
    Some(unsafe { &mut *raw })
}

/// One service round: pump the loopback queue and run the registered
/// listener service (accept/echo), so application socket calls observe
/// forward progress.
fn tcp_progress(stack: &mut orbita_net::NetworkStack) {
    // Pull in NIC frames first: ARP replies unblock held TCP segments.
    let poll = NET_POLL.load(Ordering::Relaxed);
    if !poll.is_null() {
        let poll: fn(&mut orbita_net::NetworkStack) =
            // SAFETY: installed as a fn pointer by kernel_main.
            unsafe { core::mem::transmute(poll) };
        poll(stack);
    }
    stack.tcp_pump();
    stack.tcp_tick(abi_time_ms());
    let service = TCP_SERVICE.load(Ordering::Relaxed);
    if !service.is_null() {
        let service: fn(&mut orbita_net::NetworkStack) =
            // SAFETY: installed as a fn pointer by kernel_main.
            unsafe { core::mem::transmute(service) };
        service(stack);
    }
    // The application runs synchronously inside the syscall, so the desktop
    // loop cannot drain the transmit queue for it.
    let transmit = NET_TRANSMIT.load(Ordering::Relaxed);
    if !transmit.is_null() {
        let transmit: fn(&[u8]) =
            // SAFETY: installed as a fn pointer by kernel_main.
            unsafe { core::mem::transmute(transmit) };
        while let Some(frame) = stack.take_tx_frame() {
            transmit(&frame);
        }
    }
}

/// The user load region (validated for every syscall argument).
const USER_REGION: core::ops::Range<u64> = APP_LOAD_BASE..orbita_abi::APP_END;

/// Reserve the top page and mimic the SysV post-call alignment.
const USER_STACK_TOP: u64 = orbita_abi::APP_END - 0x1000 - 8;

/// Checks the numeric range of a caller buffer before dereferencing it.
/// In the trusted legacy path the caller owns a kernel-mapped buffer.
fn user_range_ok(ptr: u64, len: u64) -> bool {
    if !RING3_EXEC.load(Ordering::Relaxed) {
        return ptr != 0 && len <= isize::MAX as u64 && ptr.checked_add(len).is_some();
    }
    orbita_abi::buffer_fits(USER_REGION, ptr, len)
}

/// Reads and validates the caller's bounded UTF-8 text. An invalid range
/// or invalid text returns `None` before the filesystem or console sees it.
///
/// # Safety
///
/// The approved user region must remain mapped and immutable for the returned
/// borrow. Checked out against the current synchronous, single-user context;
/// the trusted legacy caller must also supply readable initialized bytes.
unsafe fn user_text<'a>(address: u64, bytes: u64) -> Option<&'a str> {
    if !user_range_ok(address, bytes) {
        return None;
    }
    // SAFETY: the caller guarantees mapped, immutable memory after the range check.
    let source = unsafe { core::slice::from_raw_parts(address as *const u8, bytes as usize) };
    core::str::from_utf8(source).ok()
}

/// Map volume errors to statuses shared by path writes and read descriptors.
fn filesystem_status(error: FsError) -> AbiStatus {
    match error {
        FsError::NotFound => AbiStatus::NotFound,
        FsError::Unsupported => AbiStatus::Unsupported,
        FsError::PermissionDenied => AbiStatus::PermissionDenied,
        FsError::InvalidPath | FsError::InvalidName | FsError::NameTooLong
        | FsError::IsDirectory | FsError::NotDirectory => AbiStatus::InvalidArgument,
        _ => AbiStatus::IoError,
    }
}

fn user_endpoint6(pointer: u64) -> Option<(core::net::Ipv6Addr, u16)> {
    if !user_range_ok(pointer, 18) {
        return None;
    }
    // SAFETY: the whole 18-byte range belongs to the stopped guest.
    let bytes = unsafe { core::slice::from_raw_parts(pointer as *const u8, 18) };
    let mut address = [0u8; 16];
    address.copy_from_slice(&bytes[..16]);
    Some((
        core::net::Ipv6Addr::from(address),
        u16::from_be_bytes([bytes[16], bytes[17]]),
    ))
}

fn write_endpoint6(pointer: u64, address: core::net::Ipv6Addr, port: u16) -> bool {
    if pointer == 0 || !user_range_ok(pointer, 18) {
        return false;
    }
    let mut bytes = [0u8; 18];
    bytes[..16].copy_from_slice(&address.octets());
    bytes[16..18].copy_from_slice(&port.to_be_bytes());
    // SAFETY: the 18-byte output range was checked above.
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), pointer as *mut u8, 18) };
    true
}

fn current_identity() -> (u32, u32) {
    STARTUP.lock().as_ref().map_or((0, 0), |start| (start.uid, start.gid))
}

fn current_capabilities() -> u64 {
    STARTUP
        .lock()
        .as_ref()
        .map_or(0, |start| start.effective_capabilities)
}

fn access_failure(result: Result<(), FsError>) -> Option<u64> {
    result.err().map(|error| (-(filesystem_status(error) as i64)) as u64)
}

fn authorize_path(
    fs: &MemoryVolume, path: &str, uid: u32, gid: u32, request: AccessRequest,
) -> Option<u64> {
    access_failure(fs.check_access_path_with_caps(
        path, uid, gid, request, current_capabilities(),
    ))
}

fn authorize_parent(
    fs: &MemoryVolume, path: &str, uid: u32, gid: u32, request: AccessRequest,
) -> Option<u64> {
    if current_capabilities() & CAP_DAC_OVERRIDE != 0 {
        return None;
    }
    access_failure(fs.check_access_parent(path, uid, gid, request))
}

fn authorize_create(fs: &MemoryVolume, path: &str, uid: u32, gid: u32) -> Option<u64> {
    if current_capabilities() & CAP_DAC_OVERRIDE != 0 {
        return None;
    }
    access_failure(fs.check_create_path(path, uid, gid))
}

/// Map descriptor failures onto the additive signed syscall status space.
fn read_descriptor_status(error: ReadDescriptorError) -> AbiStatus {
    match error {
        ReadDescriptorError::BadDescriptor => AbiStatus::BadDescriptor,
        ReadDescriptorError::Limit => AbiStatus::DescriptorLimit,
        ReadDescriptorError::Filesystem(error) => filesystem_status(error),
    }
}

const DNS_CACHE_SLOTS: usize = 16;
/// Fixed client cookie carried as an EDNS0 COOKIE option by kernel queries.
static DNS_COOKIE: [u8; 8] = [0x4f, 0x52, 0x42, 0x49, 0x54, 0x41, 0x01, 0x00];
static DNS_QUERY_ID: AtomicU16 = AtomicU16::new(0x4200);

enum DnsCacheValue {
    Records(Vec<u8>),
    NoData,
    NxDomain,
}

struct DnsCacheEntry {
    name: String,
    qtype: u16,
    value: DnsCacheValue,
    expires_ms: u64,
}

static DNS_CACHE: Mutex<Vec<DnsCacheEntry>> = Mutex::new(Vec::new());

fn dns_cache_get(
    name: &str,
    qtype: u16,
    out: &mut [u8],
) -> Option<orbita_net::dns::QueryOutcome> {
    use orbita_net::dns::QueryOutcome;
    let now = abi_time_ms();
    let key = name.to_ascii_lowercase();
    let mut cache = DNS_CACHE.lock();
    cache.retain(|entry| entry.expires_ms > now);
    let entry = cache.iter().find(|entry| entry.qtype == qtype && entry.name == key)?;
    match &entry.value {
        DnsCacheValue::Records(data) => {
            if data.len() > out.len() {
                return None;
            }
            out[..data.len()].copy_from_slice(data);
            Some(QueryOutcome::Records { used: data.len(), ttl: 0 })
        }
        DnsCacheValue::NoData => Some(QueryOutcome::NoData),
        DnsCacheValue::NxDomain => Some(QueryOutcome::NxDomain),
    }
}

fn dns_cache_store(name: &str, qtype: u16, value: DnsCacheValue, ttl_seconds: u32) {
    let now = abi_time_ms();
    let ttl_ms = u64::from(ttl_seconds.clamp(1, 300)) * 1000;
    let key = name.to_ascii_lowercase();
    let mut cache = DNS_CACHE.lock();
    cache.retain(|entry| entry.expires_ms > now);
    if let Some(entry) = cache.iter_mut().find(|entry| entry.qtype == qtype && entry.name == key) {
        entry.value = value;
        entry.expires_ms = now + ttl_ms;
        return;
    }
    if cache.len() >= DNS_CACHE_SLOTS {
        cache.remove(0);
    }
    cache.push(DnsCacheEntry { name: key, qtype, value, expires_ms: now + ttl_ms });
}

fn dns_cache_put(name: &str, qtype: u16, data: &[u8], ttl_seconds: u32) {
    if data.is_empty() {
        return;
    }
    dns_cache_store(name, qtype, DnsCacheValue::Records(data.to_vec()), ttl_seconds);
}

fn dns_cache_put_negative(name: &str, qtype: u16, nxdomain: bool, ttl_seconds: u32) {
    if ttl_seconds == 0 {
        return;
    }
    let value = if nxdomain { DnsCacheValue::NxDomain } else { DnsCacheValue::NoData };
    dns_cache_store(name, qtype, value, ttl_seconds);
}

/// Resolver configuration: /etc/resolv.conf, otherwise DNS servers learned
/// from DHCPv6/RA RDNSS followed by the IPv4 interface gateway.
fn resolver_config(interface: &orbita_net::NetworkInterface) -> orbita_net::resolver::ResolverConfig {
    use orbita_net::resolver::NameServer;
    let mut config = orbita_net::resolver::ResolverConfig { ndots: 1, ..Default::default() };
    if let Some(fs) = abi_fs() {
        if let Ok(text) = fs.read_file_path("/etc/resolv.conf") {
            if let Ok(text) = core::str::from_utf8(&text) {
                config = orbita_net::resolver::parse_config(text);
            }
        }
    }
    if config.servers.is_empty() {
        for address in &interface.ipv6_dns {
            config.servers.push(NameServer::V6(*address, 53));
        }
        if let Some(gateway) = interface.gateway {
            config.servers.push(NameServer::V4(gateway, 53));
        }
    }
    config
}

fn ipv6_link_local(address: &core::net::Ipv6Addr) -> bool {
    let octets = address.octets();
    octets[0] == 0xfe && octets[1] & 0xc0 == 0x80
}

/// One DNS-over-TCP exchange after a truncated IPv4 UDP reply.
fn dns_tcp_query(
    stack: &mut orbita_net::NetworkStack,
    server: orbita_net::Ipv4Address,
    server_port: u16,
    id: u16,
    name: &str,
    qtype: u16,
    out: &mut [u8],
) -> Option<orbita_net::dns::ResponseDetails> {
    let options = [(orbita_net::dns::EDNS_OPTION_COOKIE, &DNS_COOKIE[..])];
    let mut query = [0u8; 512];
    let query_len =
        orbita_net::dns::build_query_type_edns(id, name, qtype, true, &options, &mut query)?;
    if query_len + 2 > 512 {
        return None;
    }
    let endpoint = stack.tcp_connect_ttl(server, server_port, 64)?;
    let mut established = false;
    for _ in 0..100_000 {
        tcp_progress(stack);
        match stack.tcp_state(endpoint) {
            orbita_net::tcp_state::TcpState::Established
            | orbita_net::tcp_state::TcpState::CloseWait => {
                established = true;
                break;
            }
            orbita_net::tcp_state::TcpState::Closed => break,
            _ => {}
        }
    }
    if !established {
        let _ = stack.tcp_release(endpoint);
        tcp_progress(stack);
        return None;
    }
    let mut wire = [0u8; 512];
    wire[..2].copy_from_slice(&(query_len as u16).to_be_bytes());
    wire[2..2 + query_len].copy_from_slice(&query[..query_len]);
    let mut sent = false;
    for _ in 0..10_000 {
        if stack.tcp_send(endpoint, &wire[..2 + query_len]) {
            sent = true;
            break;
        }
        tcp_progress(stack);
    }
    if !sent {
        let _ = stack.tcp_release(endpoint);
        tcp_progress(stack);
        return None;
    }
    let mut received = [0u8; 1300];
    let mut have = 0usize;
    let mut details = None;
    for _ in 0..200_000 {
        tcp_progress(stack);
        let count = stack.tcp_read(endpoint, &mut received[have..]);
        have += count;
        if have >= 2 {
            let body = u16::from_be_bytes([received[0], received[1]]) as usize;
            let want = 2 + body;
            if want <= received.len() && have >= want {
                details = orbita_net::dns::parse_outcome_details(
                    id,
                    &received[2..want],
                    qtype,
                    out,
                );
                break;
            }
            if want > received.len() {
                break;
            }
        }
        if matches!(stack.tcp_eof(endpoint), Some(true)) && count == 0 {
            break;
        }
        if stack.tcp_reset(endpoint) || stack.tcp_timed_out(endpoint) {
            break;
        }
    }
    let _ = stack.tcp_release(endpoint);
    tcp_progress(stack);
    details
}

/// One DNS-over-TCP exchange after a truncated IPv6 UDP reply.
fn dns6_tcp_query(
    stack: &mut orbita_net::NetworkStack,
    local: core::net::Ipv6Addr,
    server: core::net::Ipv6Addr,
    server_port: u16,
    id: u16,
    name: &str,
    qtype: u16,
    out: &mut [u8],
) -> Option<orbita_net::dns::ResponseDetails> {
    let options = [(orbita_net::dns::EDNS_OPTION_COOKIE, &DNS_COOKIE[..])];
    let mut query = [0u8; 512];
    let query_len =
        orbita_net::dns::build_query_type_edns(id, name, qtype, true, &options, &mut query)?;
    if query_len + 2 > 512 {
        return None;
    }
    let endpoint = stack.tcp6_connect(local, server, server_port)?;
    let mut established = false;
    for _ in 0..100_000 {
        tcp_progress(stack);
        match stack.tcp_state(endpoint) {
            orbita_net::tcp_state::TcpState::Established
            | orbita_net::tcp_state::TcpState::CloseWait => {
                established = true;
                break;
            }
            orbita_net::tcp_state::TcpState::Closed => break,
            _ => {}
        }
    }
    if !established {
        let _ = stack.tcp_release(endpoint);
        tcp_progress(stack);
        return None;
    }
    let mut wire = [0u8; 512];
    wire[..2].copy_from_slice(&(query_len as u16).to_be_bytes());
    wire[2..2 + query_len].copy_from_slice(&query[..query_len]);
    let mut sent = false;
    for _ in 0..10_000 {
        if stack.tcp_send(endpoint, &wire[..2 + query_len]) {
            sent = true;
            break;
        }
        tcp_progress(stack);
    }
    if !sent {
        let _ = stack.tcp_release(endpoint);
        tcp_progress(stack);
        return None;
    }
    let mut received = [0u8; 1300];
    let mut have = 0usize;
    let mut details = None;
    for _ in 0..200_000 {
        tcp_progress(stack);
        let count = stack.tcp_read(endpoint, &mut received[have..]);
        have += count;
        if have >= 2 {
            let body = u16::from_be_bytes([received[0], received[1]]) as usize;
            let want = 2 + body;
            if want <= received.len() && have >= want {
                details = orbita_net::dns::parse_outcome_details(
                    id,
                    &received[2..want],
                    qtype,
                    out,
                );
                break;
            }
            if want > received.len() {
                break;
            }
        }
        if matches!(stack.tcp_eof(endpoint), Some(true)) && count == 0 {
            break;
        }
        if stack.tcp_reset(endpoint) || stack.tcp_timed_out(endpoint) {
            break;
        }
    }
    let _ = stack.tcp_release(endpoint);
    tcp_progress(stack);
    details
}

/// Runs one query against a single configured name server (IPv4 or IPv6)
/// with EDNS0 DO + COOKIE and TCP fallback on truncation.
#[allow(clippy::too_many_arguments)]
fn dns_query_one(
    stack: &mut orbita_net::NetworkStack,
    interface_addr: orbita_net::Ipv4Address,
    interface_link: Option<core::net::Ipv6Addr>,
    interface_global6: Option<core::net::Ipv6Addr>,
    server: orbita_net::resolver::NameServer,
    id: u16,
    name: &str,
    qtype: u16,
    out: &mut [u8],
) -> Option<orbita_net::dns::ResponseDetails> {
    use orbita_net::dns::QueryOutcome;
    use orbita_net::resolver::NameServer;
    let options = [(orbita_net::dns::EDNS_OPTION_COOKIE, &DNS_COOKIE[..])];
    match server {
        NameServer::V4(server, server_port) => {
            let mut endpoint = None;
            for port in 53100..53200u16 {
                if let Some(id) = stack.udp_bind(interface_addr, port) {
                    endpoint = Some(id);
                    break;
                }
            }
            let endpoint = endpoint?;
            if !stack.dns_send_type_edns(
                endpoint, server, server_port, id, name, qtype, true, &options,
            ) {
                stack.udp_close(endpoint);
                return None;
            }
            let mut response = [0u8; 1232];
            let mut details = None;
            for _ in 0..200_000 {
                tcp_progress(stack);
                while let Some((length, _, _)) = stack.udp_recv(endpoint, &mut response[..]) {
                    if let Some(parsed) = orbita_net::dns::parse_outcome_details(
                        id,
                        &response[..length],
                        qtype,
                        out,
                    ) {
                        details = Some(parsed);
                        break;
                    }
                }
                if details.is_some() {
                    break;
                }
            }
            stack.udp_close(endpoint);
            if matches!(details.as_ref().map(|d| d.outcome), Some(QueryOutcome::Truncated)) {
                details = dns_tcp_query(stack, server, server_port, id, name, qtype, out);
            }
            details
        }
        NameServer::V6(server, server_port) => {
            let local = if server.is_loopback() {
                core::net::Ipv6Addr::LOCALHOST
            } else if ipv6_link_local(&server) {
                interface_link?
            } else {
                interface_global6?
            };
            let mut endpoint = None;
            for port in 53100..53200u16 {
                if let Some(id) = stack.udp6_bind(local, port) {
                    endpoint = Some(id);
                    break;
                }
            }
            let endpoint = endpoint?;
            if !stack.dns6_send_type_edns(
                endpoint, server, server_port, id, name, qtype, true, &options,
            ) {
                stack.udp6_close(endpoint);
                return None;
            }
            let mut response = [0u8; 1232];
            let mut details = None;
            for _ in 0..200_000 {
                tcp_progress(stack);
                while let Some((length, _, _)) = stack.udp6_recv(endpoint, &mut response[..]) {
                    if let Some(parsed) = orbita_net::dns::parse_outcome_details(
                        id,
                        &response[..length],
                        qtype,
                        out,
                    ) {
                        details = Some(parsed);
                        break;
                    }
                }
                if details.is_some() {
                    break;
                }
            }
            stack.udp6_close(endpoint);
            if matches!(details.as_ref().map(|d| d.outcome), Some(QueryOutcome::Truncated)) {
                details = dns6_tcp_query(stack, local, server, server_port, id, name, qtype, out);
            }
            details
        }
    }
}

/// Sends one DNS query of `qtype` and copies encoded records into `out`.
/// Caches positive answers and SOA-backed negative answers by lower-cased name
/// and type, retries over TCP on truncation, and supports IPv4/IPv6 servers.
fn dns_query_records(name: &str, qtype: u16, out: &mut [u8]) -> Option<orbita_net::dns::QueryOutcome> {
    use orbita_net::dns::QueryOutcome;
    if let Some(cached) = dns_cache_get(name, qtype, out) {
        return Some(cached);
    }
    let stack = net_stack()?;
    let (interface_addr, interface_link, interface_global6, config) = {
        let interface = stack
            .interfaces
            .iter()
            .find(|interface| interface.kind == orbita_net::InterfaceKind::Ethernet && interface.up)?;
        (
            interface.address,
            interface.link_local,
            interface.ipv6_global.map(|(address, _)| address),
            resolver_config(interface),
        )
    };
    if config.servers.is_empty() {
        return None;
    }
    for server in config.servers {
        let id = DNS_QUERY_ID.fetch_add(1, Ordering::Relaxed);
        let Some(details) = dns_query_one(
            stack,
            interface_addr,
            interface_link,
            interface_global6,
            server,
            id,
            name,
            qtype,
            out,
        ) else {
            continue;
        };
        match details.outcome {
            QueryOutcome::Records { used, ttl } => {
                if used > 0 {
                    dns_cache_put(name, qtype, &out[..used], ttl);
                }
                return Some(QueryOutcome::Records { used, ttl });
            }
            QueryOutcome::NoData => {
                if let Some(ttl) = details.negative_ttl {
                    dns_cache_put_negative(name, qtype, false, ttl);
                }
                return Some(QueryOutcome::NoData);
            }
            QueryOutcome::NxDomain => {
                if let Some(ttl) = details.negative_ttl {
                    dns_cache_put_negative(name, qtype, true, ttl);
                }
                return Some(QueryOutcome::NxDomain);
            }
            QueryOutcome::Truncated | QueryOutcome::Failed => continue,
        }
    }
    None
}

/// Resolves a host name with search/ndots, both address families, RFC 6724
/// ordering and caching. Returns the encoded record byte count.
fn resolve_host_records(name: &str, out: &mut [u8]) -> Option<usize> {
    use orbita_net::dns::QueryOutcome;
    let stack = net_stack()?;
    let (interface_addr, interface_link, interface_global6, config) = {
        let interface = stack
            .interfaces
            .iter()
            .find(|interface| interface.kind == orbita_net::InterfaceKind::Ethernet && interface.up)?;
        (
            interface.address,
            interface.link_local,
            interface.ipv6_global.map(|(address, _)| address),
            resolver_config(interface),
        )
    };
    let candidates = orbita_net::resolver::search_candidates(name, &config.search, config.ndots);
    if candidates.is_empty() {
        return None;
    }
    for candidate in candidates {
        let mut total = 0usize;
        let mut nodata = false;
        let mut failed = false;
        for qtype in [orbita_net::dns::QTYPE_A, orbita_net::dns::QTYPE_AAAA] {
            let mut part = [0u8; 1024];
            match dns_query_records(&candidate, qtype, &mut part) {
                Some(QueryOutcome::Records { used, .. }) => {
                    if used > 0 && total + used <= out.len() {
                        out[total..total + used].copy_from_slice(&part[..used]);
                        total += used;
                    }
                }
                Some(QueryOutcome::NoData) => nodata = true,
                Some(QueryOutcome::NxDomain) => {}
                Some(QueryOutcome::Truncated)
                | Some(QueryOutcome::Failed)
                | None => {
                    failed = true;
                    break;
                }
            }
        }
        if total > 0 {
            let source_v4 = (interface_addr != orbita_net::Ipv4Address::ZERO)
                .then_some(interface_addr.0);
            let source_v6 = interface_global6
                .or(interface_link)
                .map(|address| address.octets());
            let used = orbita_net::dns::sort_encoded_addresses(
                source_v4,
                source_v6,
                &mut out[..total],
            );
            return Some(used);
        }
        if failed || nodata {
            return None;
        }
    }
    None
}

const PIPE_SLOTS: usize = 8;
const PIPE_CAPACITY: usize = 4096;

struct KernelPipe {
    id: u32,
    ends: orbita_process::process_model::PipeEnds,
    data: Vec<u8>,
    read_position: usize,
    write_position: usize,
    count: usize,
}

struct ChildRecord {
    group: u32,
    pid: u32,
    parent: u32,
    status: u32,
}

static PIPES: Mutex<Vec<KernelPipe>> = Mutex::new(Vec::new());
static CHILDREN: Mutex<Vec<ChildRecord>> = Mutex::new(Vec::new());

fn pipe_create(owner: u32) -> Option<u32> {
    let mut pipes = PIPES.lock();
    if pipes.len() >= PIPE_SLOTS {
        return None;
    }
    let mut id = 0;
    while pipes.iter().any(|pipe| pipe.id == id) {
        id += 1;
    }
    let mut data = Vec::new();
    data.try_reserve_exact(PIPE_CAPACITY).ok()?;
    data.resize(PIPE_CAPACITY, 0);
    pipes.push(KernelPipe {
        id,
        ends: orbita_process::process_model::PipeEnds::new(owner),
        data,
        read_position: 0,
        write_position: 0,
        count: 0,
    });
    Some(id)
}

pub(crate) fn live_pid() -> u32 {
    STARTUP.lock().as_ref().map_or(0, |start| start.pid)
}

pub(crate) fn pipes_inherit(parent: u32, child: u32) {
    for pipe in PIPES.lock().iter_mut() { pipe.ends.inherit(parent, child); }
}

fn pipe_read(id: u32, out: &mut [u8]) -> Result<usize, AbiStatus> {
    let mut pipes = PIPES.lock();
    let pipe = pipes
        .iter_mut()
        .find(|pipe| pipe.id == id)
        .ok_or(AbiStatus::BadDescriptor)?;
    if !pipe.ends.owns(live_pid(), false) {
        return Err(AbiStatus::BadDescriptor);
    }
    if pipe.count == 0 {
        return if pipe.ends.open(true) { Err(AbiStatus::Busy) } else { Ok(0) };
    }
    let take = pipe.count.min(out.len());
    for (index, byte) in out.iter_mut().take(take).enumerate() {
        *byte = pipe.data[(pipe.read_position + index) % PIPE_CAPACITY];
    }
    pipe.read_position = (pipe.read_position + take) % PIPE_CAPACITY;
    pipe.count -= take;
    Ok(take)
}

fn pipe_write(id: u32, data: &[u8]) -> Result<usize, AbiStatus> {
    let mut pipes = PIPES.lock();
    let pipe = pipes
        .iter_mut()
        .find(|pipe| pipe.id == id)
        .ok_or(AbiStatus::BadDescriptor)?;
    if !pipe.ends.owns(live_pid(), true) {
        return Err(AbiStatus::BadDescriptor);
    }
    if !pipe.ends.open(false) {
        return Err(AbiStatus::NotFound);
    }
    let space = PIPE_CAPACITY - pipe.count;
    if space == 0 {
        return Err(AbiStatus::Busy);
    }
    let put = space.min(data.len());
    for (index, byte) in data.iter().take(put).enumerate() {
        pipe.data[(pipe.write_position + index) % PIPE_CAPACITY] = *byte;
    }
    pipe.write_position = (pipe.write_position + put) % PIPE_CAPACITY;
    pipe.count += put;
    Ok(put)
}

fn pipe_close(id: u32, writer: bool) -> AbiStatus {
    let mut pipes = PIPES.lock();
    let Some(index) = pipes.iter().position(|pipe| pipe.id == id) else {
        return AbiStatus::BadDescriptor;
    };
    let pipe = &mut pipes[index];
    if !pipe.ends.close(live_pid(), writer) { return AbiStatus::BadDescriptor; }
    if !pipe.ends.open(false) {
        pipe.count = 0;
        if !pipe.ends.open(true) { pipes.remove(index); }
    }
    AbiStatus::Ok
}

fn pipe_status(id: u32) -> Result<u64, AbiStatus> {
    let pipes = PIPES.lock();
    let pipe = pipes
        .iter()
        .find(|pipe| pipe.id == id)
        .ok_or(AbiStatus::BadDescriptor)?;
    let pid = live_pid();
    if !pipe.ends.owns(pid, false) && !pipe.ends.owns(pid, true) {
        return Err(AbiStatus::BadDescriptor);
    }
    let mut bits = 0u64;
    if pipe.count != 0 {
        bits |= 1;
    }
    if pipe.count < PIPE_CAPACITY && pipe.ends.open(false) {
        bits |= 2;
    }
    if !pipe.ends.open(true) {
        bits |= 4;
    }
    if !pipe.ends.open(false) {
        bits |= 8;
    }
    Ok(bits)
}

/// Apply close-on-exec while the replacing process still owns the live table.
pub(crate) fn exec_descriptors(owner: u32) {
    READ_DESCRIPTORS.lock().exec(|inode| {
        if let Some(fs) = abi_fs() {
            FILE_LOCKS.lock().release_matching(owner, |path| {
                fs.resolve_regular_file(path) == Ok(inode)
            });
        }
    });
    PIPES.lock().retain_mut(|pipe| {
        pipe.ends.exec(owner);
        pipe.ends.open(false) || pipe.ends.open(true)
    });
}

pub(crate) fn release_process_resources(owner: u32) {
    FILE_LOCKS.lock().release_all(owner);
    pipes_close_owner(owner);
}

fn pipes_close_owner(owner: u32) {
    PIPES.lock().retain_mut(|pipe| {
        pipe.ends.close(owner, false);
        pipe.ends.close(owner, true);
        pipe.ends.open(false) || pipe.ends.open(true)
    });
}

pub(crate) fn children_forget(parent: u32) {
    CHILDREN.lock().retain(|child| child.parent != parent);
}

/// Reassign already recorded statuses alongside the process table's live children.
pub(crate) fn reparent_records(old: u32, adopter: Option<u32>) {
    CHILDREN.lock().retain_mut(|child| {
        if child.parent != old { return true; }
        let Some(parent) = adopter else { return false };
        child.parent = parent;
        true
    });
}

pub(crate) fn record_child(pid: u32, parent: u32, group: u32, status: u32) {
    CHILDREN.lock().push(ChildRecord { pid, parent, group, status });
}

fn take_child(parent: u32, wanted: i32) -> Option<(u32, u32)> {
    use orbita_process::{Pid, process_model::matches_selector};
    let group = Pid(crate::scheduler::current_group() as u64);
    let mut children = CHILDREN.lock();
    let index = children.iter().position(|child| {
        child.parent == parent && matches_selector(wanted, group, Pid(child.pid as u64), Pid(child.group as u64))
    })?;
    let child = children.remove(index);
    Some((child.pid, child.status))
}

pub(crate) fn finish_native(code: i32) {
    REPORTED_EXIT.store(i64::from(code), Ordering::Relaxed);
    orbita_platform::log_line_fmt(format_args!("[app] exit ring3 code={code}"));
    orbita_arch_x86_64::syscall::finish_ring3(code as u64);
}

pub(crate) struct CloneFrames {
    pub(crate) frames: Vec<u64>,
}

impl orbita_mm::paging::FrameMemory for CloneFrames {
    fn alloc_frame(&mut self) -> Option<u64> {
        let frame = orbita_mm::allocate_persistent_frame()?;
        self.frames.push(frame.start.0);
        Some(frame.start.0)
    }
    fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; orbita_mm::paging::ENTRIES]> {
        // SAFETY: persistent frames come from identity-mapped usable RAM.
        Some(unsafe { &mut *(frame as *mut [u64; orbita_mm::paging::ENTRIES]) })
    }
    fn frame(&self, frame: u64) -> Option<&[u64; orbita_mm::paging::ENTRIES]> {
        // SAFETY: same identity mapping; the frame is owned by this clone.
        Some(unsafe { &*(frame as *const [u64; orbita_mm::paging::ENTRIES]) })
    }
}

impl CloneFrames {
    pub(crate) fn new() -> Self {
        Self { frames: Vec::new() }
    }

    pub(crate) fn release(self) {
        for frame in self.frames {
            orbita_mm::free_persistent_frame(orbita_mm::PageFrame {
                start: orbita_mm::PhysAddr(frame),
            });
        }
    }
}

pub(crate) struct IdentityAppMemory;

impl orbita_mm::paging::AppMemory for IdentityAppMemory {
    fn read(&self, virt: u64, out: &mut [u8]) -> bool {
        if virt == 0 || out.len() > 4096 {
            return false;
        }
        // SAFETY: the APP region is readable in the current user map.
        unsafe {
            core::ptr::copy_nonoverlapping(virt as *const u8, out.as_mut_ptr(), out.len());
        }
        true
    }
}

fn clone_translate(frames: &CloneFrames, pml4: u64, virt: u64) -> Option<u64> {
    use orbita_mm::paging::{ADDR_MASK, HUGE, HUGE_ADDR_MASK, PRESENT};
    let mut frame = pml4;
    for level in 0..4 {
        let table = frames.frame(frame)?;
        let index = ((virt >> (12 + 9 * (3 - level))) & 0x1ff) as usize;
        let entry = table[index];
        if entry & PRESENT == 0 {
            return None;
        }
        if level == 2 && entry & HUGE != 0 {
            return Some((entry & HUGE_ADDR_MASK) + (virt & 0x1f_ffff));
        }
        frame = entry & ADDR_MASK;
        if level == 3 {
            return Some(frame);
        }
    }
    None
}

/// The kernel syscall dispatcher (registered into the arch gate).
pub(crate) fn syscall_entry(nr: u64, a1: u64, _a2: u64, _a3: u64) -> u64 {
    use orbita_abi::nr as op;
    use orbita_abi::SyscallReq;

    // The self-test pair keeps working with the kernel dispatcher
    // installed (portion 6 protocol).
    match nr {
        orbita_arch_x86_64::syscall::SYSCALL_ECHO => {
            orbita_platform::log_line("ring3: syscall echo received (kernel side)");
            return a1.wrapping_add(1);
        }
        orbita_arch_x86_64::syscall::SYSCALL_DONE => {
            orbita_platform::log_line("ring3: done syscall — resuming kernel context");
            orbita_arch_x86_64::syscall::finish_ring3(0);
            return 0;
        }
        _ => {}
    }

    let signed_fs_count = matches!(nr, op::FS_READ_SIGNED | op::FS_LIST_SIGNED);
    let signed_result = signed_fs_count
        || matches!(nr, op::SOCKET_SEND | op::SOCKET_TCP_CONTROL | op::SOCKET_WAIT | op::SOCKET_TCP_KEEPALIVE | op::SOCKET_TCP_SNDBUF | op::SOCKET_TCP_INLINE | op::SOCKET_SHUTDOWN | op::SOCKET_READ | op::FS_LOCK)
        || matches!(nr, op::PROCESS_CREDENTIALS | op::PROCESS_SETRESUID | op::PROCESS_SETRESGID)
        || matches!(nr, op::CAP_GET | op::CAP_SET | op::CAP_GET_PROC | op::CAP_SET_PROC
            | op::CAP_GET_SETS | op::CAP_SET_SETS
            | op::CAP_GET_PROC_SETS | op::CAP_SET_PROC_SETS
            | op::CAP_GET_BOUNDING | op::CAP_DROP_BOUNDING
            | op::CAP_GET_AMBIENT | op::CAP_AMBIENT_RAISE
            | op::CAP_AMBIENT_LOWER | op::CAP_AMBIENT_CLEAR
            | op::PROCESS_SIGNAL_ENTRY | op::PROCESS_SIGNAL_RETURN | op::PROCESS_ALARM
            | op::SOCKET_RESOLVE_HOST | op::SOCKET_RESOLVE_PTR | op::SOCKET_RESOLVE_PTR6
            | op::PIPE_CREATE | op::PIPE_READ | op::PIPE_WRITE | op::PIPE_CLOSE
            | op::PIPE_STATUS | op::PROCESS_WAIT | op::PROCESS_CLONE_SELFTEST
            | op::PROCESS_FORK | op::PROCESS_EXEC | op::PROCESS_PPID..=op::PROCESS_SIGNAL_EXIT)
        || matches!(nr, op::SOCKET6_JOIN_MULTICAST | op::SOCKET6_LEAVE_MULTICAST)
        || matches!(nr, op::FS_FD_OPEN | op::FS_FD_READ | op::FS_FD_CLOSE | op::FS_SEEK | op::FS_EXISTS | op::FS_STAT | op::FS_LSTAT | op::FS_CHMOD | op::FS_MKDIR | op::FS_RENAME | op::FS_FD_CREATE | op::FS_FD_WRITE | op::FS_FD_APPEND | op::FS_FD_APPEND_CREATE | op::FS_FD_WRITE_POSITION
            | op::FS_SYMLINK | op::FS_READLINK | op::FS_TRUNCATE | op::FS_FSYNC | op::FS_FD_TRUNCATE | op::FS_FD_FSYNC
            | op::FS_FD_STAT | op::FS_FD_CHMOD | op::FS_FD_OPEN_WRITE
            | op::FS_LINK | op::FS_FD_OPEN_RDWR | op::FS_FD_DUP | op::FS_FD_FLAGS
            | op::FS_CHOWN | op::FS_FD_CHOWN | op::FS_LCHOWN);
    let count_error = |status: AbiStatus| {
        let code = status as i64;
        if signed_result { (-code) as u64 } else { code as u64 }
    };

    // Every v2 op travels through a request block in the user region.
    if !user_range_ok(a1, core::mem::size_of::<SyscallReq>() as u64) {
        orbita_platform::log_line_fmt(format_args!(
            "syscall: rejected req ptr 0x{a1:x} nr={nr} ring3={}",
            RING3_EXEC.load(Ordering::Relaxed)
        ));
        return count_error(AbiStatus::InvalidArgument);
    }
    // SAFETY: the checked region stays mapped throughout the synchronous
    // syscall. All request fields accept every bit pattern. Take a local
    // snapshot without requiring alignment or borrowing caller output buffers.
    let req = unsafe { ptr::read_unaligned(a1 as *const SyscallReq) };
    match nr {
        op::VIEW_SHOW | op::VIEW_EVENT | op::VIEW_TEXT | op::VIEW_WAIT | op::VIEW_PREFERENCE => {
            background::view_request(nr, req)
        }
        op::THREAD_QUANTUM if RING3_EXEC.load(Ordering::Relaxed) => {
            if orbita_arch_x86_64::user_timer::register(
                APP_LOAD_BASE..orbita_abi::STD_HEAP_BASE, req.a1, req.a2, req.a3,
            ) { 0 } else { AbiStatus::InvalidArgument as u64 }
        }
        op::THREAD_RESUME_PC if RING3_EXEC.load(Ordering::Relaxed) => {
            orbita_arch_x86_64::user_timer::take_resume_pc()
        }
        op::PROCESS_ID => STARTUP.lock().as_ref().map_or(0, |start| u64::from(start.pid)),
        op::PROCESS_UID => STARTUP.lock().as_ref().map_or(0, |start| u64::from(start.uid)),
        op::PROCESS_GID => STARTUP.lock().as_ref().map_or(0, |start| u64::from(start.gid)),
        op::PROCESS_SET_IDENTITY => {
            if req.a3 != 0 || req.a4 != 0 || req.a1 > u32::MAX as u64 || req.a2 > u32::MAX as u64 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let mut guard = STARTUP.lock();
            let Some(start) = guard.as_mut() else {
                return count_error(AbiStatus::Unsupported);
            };
            let target_uid = (req.a1 != u32::MAX as u64).then_some(req.a1 as u32);
            let target_gid = (req.a2 != u32::MAX as u64).then_some(req.a2 as u32);
            if start.uid != 0 {
                if let Some(uid) = target_uid {
                    if uid != start.uid && uid != start.saved_uid {
                        return count_error(AbiStatus::PermissionDenied);
                    }
                }
                if let Some(gid) = target_gid {
                    if gid != start.gid && gid != start.saved_gid {
                        return count_error(AbiStatus::PermissionDenied);
                    }
                }
            }
            if let Some(uid) = target_uid {
                start.uid = uid;
            }
            if let Some(gid) = target_gid {
                start.gid = gid;
            }
            0
        }
        op::PROCESS_CREDENTIALS => {
            if req.a2 < 24 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, 24)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let guard = STARTUP.lock();
            let Some(start) = guard.as_ref() else {
                return count_error(AbiStatus::Unsupported);
            };
            // SAFETY: the 24-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 24) };
            let values = [
                start.uid, start.gid, start.real_uid, start.real_gid,
                start.saved_uid, start.saved_gid,
            ];
            for (index, value) in values.iter().enumerate() {
                out[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            0
        }
        op::PROCESS_SETRESUID => {
            if req.a4 != 0 || req.a1 > u32::MAX as u64 || req.a2 > u32::MAX as u64
                || req.a3 > u32::MAX as u64
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let mut guard = STARTUP.lock();
            let Some(start) = guard.as_mut() else {
                return count_error(AbiStatus::Unsupported);
            };
            let requested = [req.a1 as u32, req.a2 as u32, req.a3 as u32];
            if start.uid != 0 {
                for value in requested {
                    if value != u32::MAX
                        && value != start.uid && value != start.real_uid
                        && value != start.saved_uid
                    {
                        return count_error(AbiStatus::PermissionDenied);
                    }
                }
            }
            if requested[0] != u32::MAX { start.real_uid = requested[0]; }
            if requested[1] != u32::MAX { start.uid = requested[1]; }
            if requested[2] != u32::MAX { start.saved_uid = requested[2]; }
            0
        }
        op::PROCESS_SETRESGID => {
            if req.a4 != 0 || req.a1 > u32::MAX as u64 || req.a2 > u32::MAX as u64
                || req.a3 > u32::MAX as u64
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let mut guard = STARTUP.lock();
            let Some(start) = guard.as_mut() else {
                return count_error(AbiStatus::Unsupported);
            };
            let requested = [req.a1 as u32, req.a2 as u32, req.a3 as u32];
            if start.gid != 0 {
                for value in requested {
                    if value != u32::MAX
                        && value != start.gid && value != start.real_gid
                        && value != start.saved_gid
                    {
                        return count_error(AbiStatus::PermissionDenied);
                    }
                }
            }
            if requested[0] != u32::MAX { start.real_gid = requested[0]; }
            if requested[1] != u32::MAX { start.gid = requested[1]; }
            if requested[2] != u32::MAX { start.saved_gid = requested[2]; }
            0
        }
        op::PROCESS_CPU_COUNT => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            u64::from(orbita_arch_x86_64::smp_ap::online_workers()) + 1
        }
        op::PROCESS_START => {
            let guard = STARTUP.lock();
            let Some(start) = guard.as_ref() else { return u64::MAX };
            let bytes = match req.a1 { 0 => &start.arguments, 1 => &start.environment, 2 => &start.cwd, _ => return u64::MAX };
            if req.a2 == 0 && req.a3 == 0 { return bytes.len() as u64; }
            if req.a3 < bytes.len() as u64 || !user_range_ok(req.a2, bytes.len() as u64) {
                return u64::MAX;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a2 as *mut u8, bytes.len()) };
            bytes.len() as u64
        }
        op::PROCESS_SPAWN | op::PROCESS_SPAWN_EX => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            }
            let Some(fs) = abi_fs() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            let invalid = (-(AbiStatus::InvalidArgument as i64)) as u64;
            let extended = nr == op::PROCESS_SPAWN_EX;
            if req.a2 == 0 || req.a2 > 4096 || req.a4 > LAUNCH_MAX as u64 {
                return invalid;
            }
            // SAFETY: the parent is stopped until the synchronous call returns.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else { return invalid };
            let package = match fs.read_file_path(path) {
                Ok(bytes) => bytes,
                Err(_) => return (-(AbiStatus::NotFound as i64)) as u64,
            };
            let Ok(executable) = orbita_process::format::OrbExec::parse(&package) else {
                return invalid;
            };
            // All data must be owned before the child replaces the parent's image.
            let (startup, io) = if extended {
                if !user_range_ok(req.a3, req.a4) { return invalid; }
                // SAFETY: bounded, checked user range in the suspended parent.
                let packet = unsafe { core::slice::from_raw_parts(req.a3 as *const u8, req.a4 as usize) };
                let Ok(launch) = Startup::decode_launch(packet) else { return invalid };
                let Ok(cwd) = core::str::from_utf8(&launch.0.cwd) else { return invalid };
                match fs.stat_path(cwd) {
                    Ok(metadata) if metadata.is_directory() => {}
                    Ok(_) => return invalid,
                    Err(err) => return (-(filesystem_status(err) as i64)) as u64,
                }
                launch
            } else {
                if req.a4 > SECTION_MAX as u64 { return invalid; }
                let arguments = if req.a4 == 0 {
                    ""
                } else {
                    // SAFETY: the same stopped parent owns this argument list.
                    let Some(args) = (unsafe { user_text(req.a3, req.a4) }) else { return invalid };
                    args
                };
                let fields = arguments.split_terminator('\0').skip(1);
                let guard = STARTUP.lock();
                let Some(parent) = guard.as_ref() else { return invalid };
                let Ok(mut start) = Startup::with_packed_environment(
                    executable.name(), fields, &parent.environment,
                ) else { return invalid };
                start.cwd.clone_from(&parent.cwd);
                (start, ChildIo::legacy())
            };
            let pid = u64::from(startup.pid);
            let parent_pid = STARTUP.lock().as_ref().map(|start| start.pid).unwrap_or(0);
            match run_nested_child(fs, executable.payload(), startup, io) {
                Ok(code) => {
                    pipes_close_owner(pid as u32);
                    children_forget(pid as u32);
                    record_child(pid as u32, parent_pid, crate::scheduler::current_group(), (code as u32 & 255) << 8);
                    crate::scheduler::notify_child();
                    if extended {
                        (pid << 32) | u64::from(code as u32)
                    } else {
                        code as u64
                    }
                }
                Err(_) => (-(AbiStatus::IoError as i64)) as u64,
            }
        }
        op::PROCESS_CHILD_OUTPUT => {
            let guard = CHILD_OUTPUT.lock();
            let Some((stdout, stderr)) = guard.as_ref() else { return u64::MAX };
            let bytes = match req.a1 {
                0 => stdout,
                1 => stderr,
                _ => return u64::MAX,
            };
            if req.a2 == 0 && req.a3 == 0 {
                return bytes.len() as u64;
            }
            if req.a3 < bytes.len() as u64 || !user_range_ok(req.a2, bytes.len() as u64) {
                return u64::MAX;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a2 as *mut u8, bytes.len()) };
            bytes.len() as u64
        }
        op::APPEARANCE_SNAPSHOT => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return AbiStatus::InvalidArgument as u64;
            }
            crate::appearance::wire()
        }
        op::STDOUT_WRITE | op::STDERR_WRITE => {
            if !user_range_ok(req.a1, req.a2) {
                return AbiStatus::InvalidArgument as u64;
            }
            // SAFETY: checked immutable guest bytes for this call only.
            let bytes = unsafe { core::slice::from_raw_parts(req.a1 as *const u8, req.a2 as usize) };
            match ChildIo::route(&mut CHILD_IO.lock(), nr == op::STDERR_WRITE, bytes) {
                Ok(false) => return 0,
                Err(_) => return AbiStatus::IoError as u64,
                Ok(true) => {}
            }
            let Ok(text) = core::str::from_utf8(bytes) else {
                return AbiStatus::InvalidArgument as u64;
            };
            orbita_platform::log_line_fmt(format_args!("[app] {text}"));
            STDOUT.lock().push(String::from(text));
            0
        }
        op::FS_EXISTS => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a2 > 4096 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if req.a2 == 0 {
                return 0;
            }
            // The guest is stopped while the kernel reads the checked path.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Some(volume) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            let (uid, gid) = current_identity();
            if let Err(FsError::PermissionDenied) = volume.check_access_path_with_caps(
                path, uid, gid, AccessRequest::NONE, current_capabilities(),
            ) {
                return count_error(AbiStatus::PermissionDenied);
            }
            volume.try_exists(path).map_or_else(
                |error| count_error(read_descriptor_status(ReadDescriptorError::Filesystem(error))),
                u64::from,
            )
        }
        op::FS_STAT => {
            if req.a3 == 0 || req.a4 != orbita_abi::FILE_STAT_SIZE
                || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the guest is stopped and the kernel checks the path bytes.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::NONE) {
                return error;
            }
            match fs.stat_path(path) {
                Ok(metadata) => {
                    let directory = metadata.is_directory();
                    let stat = orbita_abi::FileStat {
                        size: if directory { 0 } else { metadata.size_bytes },
                        kind: u32::from(directory),
                        mode: metadata.permissions.0 as u32,
                        uid: metadata.uid,
                        gid: metadata.gid,
                    };
                    // SAFETY: a3/a4 are a checked user range of exactly this type.
                    unsafe { ptr::write_unaligned(req.a3 as *mut orbita_abi::FileStat, stat) };
                    0
                }
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_LSTAT => {
            if req.a3 == 0 || req.a4 != orbita_abi::FILE_STAT_SIZE
                || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the guest is stopped and the kernel checks the path bytes.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            match fs.stat_path_nofollow(path) {
                Ok(metadata) => {
                    let kind = if metadata.file_type == orbita_fs::FileType::Symlink {
                        2
                    } else {
                        u32::from(metadata.is_directory())
                    };
                    let stat = orbita_abi::FileStat {
                        size: if metadata.is_directory() { 0 } else { metadata.size_bytes },
                        kind,
                        mode: metadata.permissions.0 as u32,
                        uid: metadata.uid,
                        gid: metadata.gid,
                    };
                    // SAFETY: a3/a4 are a checked user range of exactly this type.
                    unsafe { ptr::write_unaligned(req.a3 as *mut orbita_abi::FileStat, stat) };
                    0
                }
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_SYMLINK => {
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: both paths are checked while the guest is stopped.
            let (Some(path), Some(target)) = (unsafe { user_text(req.a1, req.a2) },
                unsafe { user_text(req.a3, req.a4) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_parent(fs, path, uid, gid, AccessRequest::CREATE) {
                return error;
            }
            match fs.create_symlink_path(path, target) {
                Ok(()) => 0,
                Err(error) => {
                    orbita_platform::log_line_fmt(format_args!(
                        "Orbita OS: symlink error {error:?} path={path} target={target}"
                    ));
                    count_error(filesystem_status(error))
                }
            }
        }
        op::FS_LINK => {
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: both paths are checked while the guest is stopped.
            let (Some(old), Some(new_path)) = (unsafe { user_text(req.a1, req.a2) },
                unsafe { user_text(req.a3, req.a4) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, old, uid, gid, AccessRequest::NONE) {
                return error;
            }
            if let Some(error) = authorize_parent(fs, new_path, uid, gid, AccessRequest::CREATE) {
                return error;
            }
            match fs.create_hard_link_path(old, new_path) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_READLINK => {
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the path is checked while the guest is stopped.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_parent(fs, path, uid, gid, AccessRequest::EXECUTE) {
                return error;
            }
            let target = match fs.read_link_path(path) {
                Ok(target) => target,
                Err(error) => return count_error(filesystem_status(error)),
            };
            if req.a3 == 0 {
                if req.a4 != 0 {
                    return count_error(AbiStatus::InvalidArgument);
                }
                return target.len() as u64;
            }
            if target.len() as u64 > req.a4 || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::BufferTooSmall);
            }
            // SAFETY: a validated user-range buffer of a4 bytes.
            unsafe {
                ptr::copy_nonoverlapping(target.as_ptr(), req.a3 as *mut u8, target.len())
            };
            target.len() as u64
        }
        op::FS_TRUNCATE => {
            if req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the path is checked while the guest is stopped.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::WRITE) {
                return error;
            }
            match fs.truncate_path(path, req.a3) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_FSYNC => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the path is checked while the guest is stopped.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            match fs.flush_path(path) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_FD_TRUNCATE | op::FS_FD_FSYNC => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            let result = if nr == op::FS_FD_TRUNCATE {
                READ_DESCRIPTORS.lock().truncate(fs, req.a1, req.a2)
            } else {
                READ_DESCRIPTORS.lock().flush(fs, req.a1)
            };
            result.map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |()| 0,
            )
        }
        op::FS_FD_STAT => {
            if req.a4 != 0 || req.a2 == 0 || req.a3 != orbita_abi::FILE_STAT_SIZE
                || !user_range_ok(req.a2, req.a3) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            let metadata = match READ_DESCRIPTORS.lock().stat(fs, req.a1) {
                Ok(metadata) => metadata,
                Err(error) => return count_error(read_descriptor_status(error)),
            };
            let directory = metadata.is_directory();
            let stat = orbita_abi::FileStat {
                size: if directory { 0 } else { metadata.size_bytes },
                kind: u32::from(directory),
                mode: metadata.permissions.0 as u32,
                uid: metadata.uid,
                gid: metadata.gid,
            };
            // SAFETY: a2/a3 are a checked user range of exactly this type.
            unsafe { ptr::write_unaligned(req.a2 as *mut orbita_abi::FileStat, stat) };
            0
        }
        op::FS_FD_CHMOD => {
            if req.a3 != 0 || req.a4 != 0 || req.a2 > 0o7777 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            let (uid, _) = current_identity();
            if uid != 0 {
                let metadata = match READ_DESCRIPTORS.lock().stat(fs, req.a1) {
                    Ok(metadata) => metadata,
                    Err(error) => return count_error(read_descriptor_status(error)),
                };
                if metadata.uid != uid {
                    return count_error(AbiStatus::PermissionDenied);
                }
            }
            READ_DESCRIPTORS.lock().chmod(fs, req.a1, req.a2 as u32).map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |()| 0,
            )
        }
        op::FS_CHMOD => {
            if req.a4 != 0 || req.a3 > 0o7777 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the guest is stopped and the kernel checks the path bytes.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, _) = current_identity();
            if let Some(error) = access_failure(fs.check_owner_path_with_caps(path, uid, current_capabilities())) {
                return error;
            }
            match fs.set_permissions_path(path, orbita_fs::InodePermissions(req.a3 as u16)) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_CHOWN | op::FS_LCHOWN => {
            if req.a3 > u32::MAX as u64 || req.a4 > u32::MAX as u64 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            if uid != 0 {
                return count_error(AbiStatus::PermissionDenied);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the guest is stopped and the kernel checks the path bytes.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let result = if nr == op::FS_LCHOWN {
                // LCHOWN changes the symlink itself, never its target.
                fs.set_owner_path_nofollow(path, req.a3 as u32, req.a4 as u32)
            } else {
                fs.set_owner_path(path, req.a3 as u32, req.a4 as u32)
            };
            match result {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_FD_CHOWN => {
            if req.a2 > u32::MAX as u64 || req.a3 > u32::MAX as u64 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            if uid != 0 {
                return count_error(AbiStatus::PermissionDenied);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            READ_DESCRIPTORS.lock().chown(fs, req.a1, req.a2 as u32, req.a3 as u32)
                .map_or_else(
                    |error| count_error(read_descriptor_status(error)),
                    |()| 0,
                )
        }
        op::FS_LOCK => {
            if req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Some(pid) = STARTUP.lock().as_ref().map(|start| start.pid) else {
                return count_error(AbiStatus::Unsupported);
            };
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::NONE) {
                return error;
            }
            let mut locks = FILE_LOCKS.lock();
            match req.a3 {
                0 => {
                    locks.unlock(pid, path);
                    0
                }
                1 | 2 if locks.acquire(pid, path, req.a3 == 2) => 0,
                1 | 2 => count_error(AbiStatus::Busy),
                _ => count_error(AbiStatus::InvalidArgument),
            }
        }
        op::FS_MKDIR => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the guest is stopped and the kernel checks the path bytes.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_create(fs, path, uid, gid) {
                return error;
            }
            match fs.create_dir_all(path) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_RENAME => {
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: both paths are checked while the guest is stopped.
            let (Some(old), Some(new)) = (unsafe { user_text(req.a1, req.a2) },
                unsafe { user_text(req.a3, req.a4) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_parent(fs, old, uid, gid, AccessRequest::CREATE) {
                return error;
            }
            if let Some(error) = authorize_parent(fs, new, uid, gid, AccessRequest::CREATE) {
                return error;
            }
            match fs.rename_path(old, new) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::FS_SEEK_CAPS if RING3_EXEC.load(Ordering::Relaxed) => op::FS_SEEK_V1,
        op::FS_SIGNED_CAPS => op::FS_SIGNED_V1,
        op::FS_FD_CAPS if RING3_EXEC.load(Ordering::Relaxed) => op::FS_FD_V1,
        op::FS_FD_WRITE_CAPS if !cfg!(feature = "live-usb")
            && RING3_EXEC.load(Ordering::Relaxed)
            && !ABI_FS.load(Ordering::Relaxed).is_null()
            && req.a1 == 0 && req.a2 == 0 && req.a3 == 0 && req.a4 == 0 =>
        {
            op::FS_FD_WRITE_V1
        }
        op::FS_FD_APPEND_CAPS if !cfg!(feature = "live-usb")
            && RING3_EXEC.load(Ordering::Relaxed)
            && !ABI_FS.load(Ordering::Relaxed).is_null()
            && req.a1 == 0 && req.a2 == 0 && req.a3 == 0 && req.a4 == 0 =>
        {
            op::FS_FD_APPEND_V1
        }
        op::FS_FD_APPEND_CREATE_CAPS if !cfg!(feature = "live-usb")
            && RING3_EXEC.load(Ordering::Relaxed)
            && !ABI_FS.load(Ordering::Relaxed).is_null()
            && req.a1 == 0 && req.a2 == 0 && req.a3 == 0 && req.a4 == 0 =>
        {
            op::FS_FD_APPEND_CREATE_V1
        }
        op::FS_FD_CREATE | op::FS_FD_APPEND | op::FS_FD_APPEND_CREATE |
        op::FS_FD_WRITE | op::FS_FD_WRITE_POSITION => {
            if cfg!(feature = "live-usb") || !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(volume) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            if nr == op::FS_FD_WRITE_POSITION {
                if req.a2 != 0 || req.a3 != 0 {
                    return count_error(AbiStatus::InvalidArgument);
                }
                return READ_DESCRIPTORS.lock().write_position(req.a1)
                    .unwrap_or_else(|error| count_error(read_descriptor_status(error)));
            }
            if matches!(nr, op::FS_FD_CREATE | op::FS_FD_APPEND | op::FS_FD_APPEND_CREATE) {
                if req.a3 != 0 || !(1..=4096).contains(&req.a2) {
                    return count_error(AbiStatus::InvalidArgument);
                }
                // SAFETY: the stopped guest's entire path is checked by user_text.
                let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                    return count_error(AbiStatus::InvalidArgument);
                };
                let (uid, gid) = current_identity();
                let failure = if nr == op::FS_FD_APPEND {
                    authorize_path(volume, path, uid, gid, AccessRequest::WRITE)
                } else {
                    authorize_create(volume, path, uid, gid)
                };
                if let Some(error) = failure {
                    return error;
                }
                let mut table = READ_DESCRIPTORS.lock();
                let result = match nr {
                    op::FS_FD_CREATE => table.create(volume, path),
                    op::FS_FD_APPEND => table.open_append(volume, path),
                    _ => table.open_append_or_create(volume, path),
                };
                return result.unwrap_or_else(|error| count_error(read_descriptor_status(error)));
            }
            if req.a3 > op::FS_FD_WRITE_MAX || (req.a3 != 0 && !user_range_ok(req.a2, req.a3)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let bytes = if req.a3 == 0 {
                &[]
            } else {
                // SAFETY: a nonempty source was checked in the current stopped
                // guest's mapping; it does not alias the kernel-owned volume.
                unsafe { core::slice::from_raw_parts(req.a2 as *const u8, req.a3 as usize) }
            };
            READ_DESCRIPTORS.lock().write(volume, req.a1, bytes).map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |written| written as u64,
            )
        }
        op::FS_FD_OPEN_WRITE => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a3 != 0 || req.a4 != 0 || !(1..=4096).contains(&req.a2) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the synchronous guest cannot mutate its checked path.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::WRITE) {
                return error;
            }
            READ_DESCRIPTORS.lock().open_write(fs, path).map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |token| token,
            )
        }
        op::FS_FD_OPEN_RDWR => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a3 != 0 || req.a4 != 0 || !(1..=4096).contains(&req.a2) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else { return count_error(AbiStatus::Unsupported) };
            // SAFETY: the synchronous guest cannot mutate its checked path.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::READ_WRITE) {
                return error;
            }
            READ_DESCRIPTORS.lock().open_readwrite(fs, path).map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |token| token,
            )
        }
        op::FS_FD_FLAGS => {
            if req.a2 > 1 || req.a3 & !0x80800 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let set = (req.a2 == 1).then_some(req.a3);
            if req.a1 & !0x08000007 == 0x30000000 {
                let pid = live_pid();
                return PIPES.lock().iter_mut()
                    .find(|p| u64::from(p.id) == req.a1 & 7)
                    .and_then(|p| p.ends.flags(pid, req.a1 & 0x08000000 != 0, set))
                    .unwrap_or_else(|| count_error(AbiStatus::BadDescriptor));
            }
            READ_DESCRIPTORS.lock().flags(req.a1, set.map(|f| f & 0x80000 != 0))
                .unwrap_or_else(|error| count_error(read_descriptor_status(error)))
        }
        op::FS_FD_DUP => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            READ_DESCRIPTORS.lock().dup(req.a1, req.a2).map_or_else(
                |error| count_error(read_descriptor_status(error)),
                |token| token,
            )
        }
        op::FS_FD_OPEN | op::FS_FD_READ | op::FS_FD_CLOSE | op::FS_SEEK => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if nr == op::FS_FD_CLOSE {
                if req.a2 != 0 || req.a3 != 0 {
                    return count_error(AbiStatus::InvalidArgument);
                }
                return READ_DESCRIPTORS.lock().close(req.a1)
                    .map_or_else(|error| count_error(read_descriptor_status(error)), |()| 0);
            }
            let Some(volume) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            if nr == op::FS_SEEK {
                return READ_DESCRIPTORS.lock().seek(volume, req.a1, req.a2 as i64, req.a3)
                    .unwrap_or_else(|error| count_error(read_descriptor_status(error)));
            }
            if nr == op::FS_FD_OPEN {
                if req.a3 != 0 {
                    return count_error(AbiStatus::Unsupported);
                }
                if !(1..=4096).contains(&req.a2) {
                    return count_error(AbiStatus::InvalidArgument);
                }
                // SAFETY: the synchronous guest cannot mutate its checked path.
                let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                    return count_error(AbiStatus::InvalidArgument);
                };
                let (uid, gid) = current_identity();
                if let Some(error) = authorize_path(volume, path, uid, gid, AccessRequest::READ) {
                    return error;
                }
                return READ_DESCRIPTORS.lock().open(volume, path)
                    .unwrap_or_else(|error| count_error(read_descriptor_status(error)));
            }
            if req.a3 > op::FS_FD_READ_MAX || (req.a3 != 0 && !user_range_ok(req.a2, req.a3)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let bytes = match READ_DESCRIPTORS.lock().read(volume, req.a1, req.a3 as usize) {
                Ok(bytes) => bytes,
                Err(error) => return count_error(read_descriptor_status(error)),
            };
            if !bytes.is_empty() {
                // SAFETY: the entire nonempty destination was range checked above.
                // Bytes are owned by the kernel volume; the guest is stopped and
                // the destination cannot overlap the kernel-owned source.
                unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a2 as *mut u8, bytes.len()) };
            }
            bytes.len() as u64
        }
        op::FS_READ | op::FS_LIST | op::FS_READ_SIGNED | op::FS_LIST_SIGNED => {
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            // SAFETY: current app is stopped and the borrow ends before any copy out.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let (uid, gid) = current_identity();
            let request = if matches!(nr, op::FS_READ | op::FS_READ_SIGNED) {
                AccessRequest::READ
            } else {
                AccessRequest::LIST
            };
            if let Some(error) = authorize_path(fs, path, uid, gid, request) {
                return error;
            }
            let result = if matches!(nr, op::FS_READ | op::FS_READ_SIGNED) {
                fs.read_file_path(path)
            } else {
                fs.list_path(path).map(|listing| {
                    let mut text = String::new();
                    for entry in listing.entries {
                        text.push_str(&entry.name);
                        if entry.metadata.is_directory() {
                            text.push('/');
                        }
                        text.push('\n');
                    }
                    text.into_bytes()
                })
            };
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error) => {
                    let status = match error {
                        _ if !signed_fs_count => AbiStatus::NotFound,
                        FsError::NotFound => AbiStatus::NotFound,
                        FsError::InvalidPath | FsError::InvalidName | FsError::NameTooLong
                        | FsError::IsDirectory | FsError::NotDirectory => AbiStatus::InvalidArgument,
                        FsError::Unsupported => AbiStatus::Unsupported,
                        FsError::PermissionDenied => AbiStatus::PermissionDenied,
                        _ => AbiStatus::IoError,
                    };
                    return count_error(status);
                }
            };
            if req.a3 == 0 {
                if signed_fs_count && req.a4 != 0 {
                    return count_error(AbiStatus::InvalidArgument);
                }
                return bytes.len() as u64;
            }
            if bytes.len() as u64 > req.a4 || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::BufferTooSmall);
            }
            // SAFETY: validated user-range buffer of a4 bytes.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a3 as *mut u8, bytes.len()) };
            bytes.len() as u64
        }
        op::FS_WRITE => {
            let Some(fs) = abi_fs() else {
                return AbiStatus::Unsupported as i64 as u64;
            };
            if !user_range_ok(req.a3, req.a4) {
                return AbiStatus::InvalidArgument as i64 as u64;
            }
            // SAFETY: input buffers are read-only during the syscall.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return AbiStatus::InvalidArgument as i64 as u64;
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_create(fs, path, uid, gid) {
                return error;
            }
            // SAFETY: validated user-range bytes.
            let data = unsafe { core::slice::from_raw_parts(req.a3 as *const u8, req.a4 as usize) };
            match fs.replace_file_path(path, data) {
                Ok(()) => 0,
                Err(error) => filesystem_status(error) as u64,
            }
        }
        op::FS_DELETE => {
            let Some(fs) = abi_fs() else {
                return AbiStatus::Unsupported as i64 as u64;
            };
            // SAFETY: input buffers are read-only during the syscall.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return AbiStatus::InvalidArgument as i64 as u64;
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_parent(fs, path, uid, gid, AccessRequest::CREATE) {
                return error;
            }
            status_of(fs.remove_path(path)) as i64 as u64
        }
        op::TIME_MS => abi_time_ms(),
        op::TIME_UNIX => {
            if req.a1 == op::TIME_UNIX_V1 && req.a2 == 0 && req.a3 == 0 && req.a4 == 0 {
                return op::TIME_UNIX_V1;
            }
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return AbiStatus::InvalidArgument as u64;
            }
            match crate::gui::unix_time() {
                Some(seconds) => seconds,
                // An RTC with impossible fields must not masquerade as the
                // Unix epoch; report an explicit negative status instead.
                None => (-(AbiStatus::IoError as i64)) as u64,
            }
        }
        op::OS_INFO => fill_text_buf(&OS_INFO.lock().clone(), &req),
        op::NET_INTERFACES => fill_text_buf(&NET_INFO.lock().clone(), &req),
        op::SOCKET_CONNECT => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            let ip = orbita_net::Ipv4Address::new([
                (req.a1 >> 24) as u8,
                (req.a1 >> 16) as u8,
                (req.a1 >> 8) as u8,
                req.a1 as u8,
            ]);
            stack.tcp_tick(abi_time_ms());
            let ttl = match req.a3 {
                0 => 64,
                1..=255 => req.a3 as u8,
                _ => return (-(AbiStatus::InvalidArgument as i64)) as u64,
            };
            match stack.tcp_connect_ttl(ip, req.a2 as u16, ttl) {
                // Complete the handshake synchronously where possible
                // (loopback resolves in one round).
                Some(id) => {
                    for _ in 0..4 {
                        tcp_progress(stack);
                        if stack.tcp_state(id)
                            == orbita_net::tcp_state::TcpState::Established
                        {
                            break;
                        }
                    }
                    id as u64
                }
                None => (-(AbiStatus::IoError as i64)) as u64,
            }
        }
        op::SOCKET6_TCP_CONNECT => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a4 != 0 || req.a3 > 255 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let (Some(local), Some(peer)) =
                (user_endpoint6(req.a1), user_endpoint6(req.a2))
            else {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            };
            let ttl = if req.a3 == 0 { 64 } else { req.a3 as u8 };
            let Some(id) = stack.tcp6_connect(local.0, peer.0, peer.1) else {
                return (-(AbiStatus::IoError as i64)) as u64;
            };
            for _ in 0..8 {
                tcp_progress(stack);
                if matches!(
                    stack.tcp_state(id),
                    orbita_net::tcp_state::TcpState::Established
                        | orbita_net::tcp_state::TcpState::CloseWait
                ) {
                    break;
                }
            }
            let _ = ttl;
            id as u64
        }
        op::SOCKET6_TCP_LISTEN => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            let Some((local, port)) = user_endpoint6(req.a1) else {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            };
            stack.tcp6_listen_at(local, port).map_or(
                (-(AbiStatus::InvalidArgument as i64)) as u64,
                |id| id as u64,
            )
        }
        op::SOCKET6_LOCAL | op::SOCKET6_PEER => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            let result = if nr == op::SOCKET6_LOCAL {
                stack.tcp6_local(req.a1 as usize)
            } else {
                stack.tcp6_peer(req.a1 as usize)
            };
            match result {
                Some((address, port)) if write_endpoint6(req.a2, address, port) => 18,
                Some(_) => count_error(AbiStatus::InvalidArgument),
                None => count_error(AbiStatus::InvalidArgument),
            }
        }
        op::SOCKET6_UDP_BIND => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            let Some((local, port)) = user_endpoint6(req.a1) else {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            };
            stack.udp6_bind(local, port).map_or(
                (-(AbiStatus::InvalidArgument as i64)) as u64,
                |id| id as u64,
            )
        }
        op::SOCKET6_UDP_CONNECT => {
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            let Some((peer, port)) = user_endpoint6(req.a2) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if stack.udp6_connect(req.a1 as usize, peer, port) { 0 }
            else { count_error(AbiStatus::InvalidArgument) }
        }
        op::SOCKET6_SENDTO => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a3 > 1472 || (req.a3 != 0 && !user_range_ok(req.a2, req.a3)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the nonempty payload range was checked above.
            let payload = unsafe {
                if req.a3 == 0 { &[] }
                else { core::slice::from_raw_parts(req.a2 as *const u8, req.a3 as usize) }
            };
            let Some((destination, port)) = user_endpoint6(req.a4) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if stack.udp6_send_to(req.a1 as usize, destination, port, payload) {
                req.a3
            } else {
                count_error(AbiStatus::IoError)
            }
        }
        op::SOCKET6_RECV | op::SOCKET6_PEEK => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a3 != 0 && !user_range_ok(req.a2, req.a3) {
                return count_error(AbiStatus::InvalidArgument);
            }
            if req.a4 != 0 && !user_range_ok(req.a4, 18) {
                return count_error(AbiStatus::InvalidArgument);
            }
            tcp_progress(stack);
            // SAFETY: an empty buffer uses an empty slice.
            let buffer = if req.a3 == 0 {
                &mut [][..]
            } else {
                unsafe { core::slice::from_raw_parts_mut(req.a2 as *mut u8, req.a3 as usize) }
            };
            let packet = if nr == op::SOCKET6_PEEK {
                stack.udp6_peek(req.a1 as usize, buffer)
            } else {
                stack.udp6_recv(req.a1 as usize, buffer)
            };
            match packet {
                Some((count, source, port)) => {
                    if req.a4 != 0 && !write_endpoint6(req.a4, source, port) {
                        return count_error(AbiStatus::InvalidArgument);
                    }
                    count as u64
                }
                None => u64::MAX,
            }
        }
        op::SOCKET6_JOIN_MULTICAST | op::SOCKET6_LEAVE_MULTICAST => {
            if req.a2 == 0 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a2, 16)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else {
                return count_error(AbiStatus::Unsupported);
            };
            // SAFETY: the 16-byte group was range checked above.
            let raw = unsafe { core::slice::from_raw_parts(req.a2 as *const u8, 16) };
            let mut octets = [0u8; 16];
            octets.copy_from_slice(raw);
            let group = core::net::Ipv6Addr::from(octets);
            let changed = if nr == op::SOCKET6_JOIN_MULTICAST {
                stack.udp6_join_multicast(req.a1 as usize, group)
            } else {
                stack.udp6_leave_multicast(req.a1 as usize, group)
            };
            if changed { 0 } else { count_error(AbiStatus::InvalidArgument) }
        }
        op::SOCKET_SHUTDOWN => {
            if !(1..=3).contains(&req.a2) || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            let ok = stack.tcp_shutdown(req.a1 as usize, req.a2 & 1 != 0, req.a2 & 2 != 0);
            tcp_progress(stack);
            if ok { 0 } else { count_error(AbiStatus::BadDescriptor) }
        }
        op::SOCKET_TCP_CONTROL => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            let id = req.a1 as usize;
            if req.a4 != 0 { return count_error(AbiStatus::InvalidArgument); }
            let ok = match req.a2 {
                1 if req.a3 <= 1 => stack.tcp_nodelay(id, req.a3 != 0),
                2 if (1..=65535).contains(&req.a3) => stack.tcp_receive_limit(id, req.a3 as u16),
                3 if req.a3 == 0 => stack.tcp_abort(id),
                4 if req.a3 == 0 => return stack.tcp_lingering(id) as u64,
                _ => return count_error(AbiStatus::InvalidArgument),
            };
            if !ok { return count_error(AbiStatus::BadDescriptor); }
            tcp_progress(stack);
            0
        }
        op::SOCKET_WAIT => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a2 > 1 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let event = crate::net_irq::wait(stack, req.a1, req.a2 != 0);
            if event > 0 { tcp_progress(stack); }
            event as u64
        }
        op::SOCKET_TCP_KEEPALIVE => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a2 > 32767 || !(1..=32767).contains(&req.a3) || !(1..=127).contains(&req.a4) {
                return count_error(AbiStatus::InvalidArgument);
            }
            stack.tcp_tick(abi_time_ms());
            if stack.tcp_keepalive(req.a1 as usize, req.a2 as u32, req.a3 as u32, req.a4 as u8) { 0 }
            else { count_error(AbiStatus::BadDescriptor) }
        }
        op::SOCKET_TCP_SNDBUF => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a3 != 0 || req.a4 != 0 || !(1..=65535).contains(&req.a2) {
                return count_error(AbiStatus::InvalidArgument);
            }
            if stack.tcp_set_send_limit(req.a1 as usize, req.a2 as usize) { 0 }
            else { count_error(AbiStatus::BadDescriptor) }
        }
        op::SOCKET_TCP_INLINE => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            if req.a2 > 1 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if stack.tcp_inline(req.a1 as usize, req.a2 != 0) { 0 }
            else { count_error(AbiStatus::BadDescriptor) }
        }
        op::SOCKET_READ => {
            let Some(stack) = net_stack() else { return count_error(AbiStatus::Unsupported) };
            let id = req.a1 as usize;
            let cap = match req.a4 {
                0 | 1 => req.a3.min(512),
                2 | 5 => req.a3,
                3 | 4 => req.a3.min(1),
                _ => return count_error(AbiStatus::InvalidArgument),
            };
            if cap != 0 && !user_range_ok(req.a2, cap) {
                return count_error(AbiStatus::InvalidArgument);
            }
            if cap == 0 { return 0; }
            tcp_progress(stack);
            // SAFETY: the checked nonempty destination belongs to this caller.
            let buf = unsafe { core::slice::from_raw_parts_mut(req.a2 as *mut u8, cap as usize) };
            if stack.tcp_reset(id) { return count_error(AbiStatus::ConnectionReset); }
            if stack.tcp_timed_out(id) { return (-(AbiStatus::TimedOut as i64)) as u64; }
            if req.a4 == 3 || req.a4 == 4 {
                return match stack.tcp_urgent(id, req.a4 == 4) {
                    Some(byte) => { buf[0] = byte; 1 }
                    None => count_error(AbiStatus::InvalidArgument),
                };
            }
            if req.a4 == 2 && stack.tcp_peek_ready(id, buf.len()) == Some(false) {
                return count_error(AbiStatus::Busy);
            }
            let count = if req.a4 != 0 { stack.tcp_peek(id, buf) } else { stack.tcp_read(id, buf) };
            if count != 0 { return count as u64; }
            match stack.tcp_eof(id) {
                Some(true) => 0,
                Some(false) => count_error(AbiStatus::Busy),
                None => count_error(AbiStatus::BadDescriptor),
            }
        }
        op::SOCKET_SEND => {
            let Some(stack) = net_stack() else {
                return count_error(AbiStatus::Unsupported);
            };
            tcp_progress(stack);
            if stack.tcp_reset(req.a1 as usize) { return (-(AbiStatus::ConnectionReset as i64)) as u64; }
            if stack.tcp_timed_out(req.a1 as usize) { return (-(AbiStatus::TimedOut as i64)) as u64; }
            if !stack.tcp_state(req.a1 as usize).can_send_data() {
                return count_error(AbiStatus::BadDescriptor);
            }
            let space = stack.tcp_send_space(req.a1 as usize);
            if req.a3 == 0 { return 0; }
            if space == 0 { return count_error(AbiStatus::Busy); }
            let (ptr, len) = (req.a2, (req.a3.min(512) as usize).min(space));
            if !user_range_ok(ptr, len as u64) {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: validated user-range bytes.
            let data = unsafe { core::slice::from_raw_parts(ptr as *const u8, len) };
            if req.a4 > 1 { return count_error(AbiStatus::InvalidArgument); }
            let sent = stack.tcp_send_flags(req.a1 as usize, data, req.a4 == 1 && req.a3 == len as u64);
            tcp_progress(stack);
            if sent { len as u64 } else { 0 }
        }
        op::SOCKET_RECV => {
            let Some(stack) = net_stack() else {
                return AbiStatus::Unsupported as i64 as u64;
            };
            const READ_CHUNK: usize = 512;
            let cap = req.a3.min(READ_CHUNK as u64) as usize;
            if cap == 0 {
                return 0;
            }
            if !user_range_ok(req.a2, cap as u64) {
                return AbiStatus::InvalidArgument as i64 as u64;
            }
            // Consume only the bytes we can return; don't discard a TCP
            // receive queue when an app provides a short buffer.
            let mut data = [0; READ_CHUNK];
            for _ in 0..4 {
                tcp_progress(stack);
                let n = stack.tcp_read(req.a1 as usize, &mut data[..cap]);
                if n != 0 {
                    // SAFETY: n <= cap and the destination was validated.
                    unsafe { ptr::copy_nonoverlapping(data.as_ptr(), req.a2 as *mut u8, n) };
                    return n as u64;
                }
            }
            match stack.tcp_state(req.a1 as usize) {
                orbita_net::tcp_state::TcpState::Closed => {
                    AbiStatus::IoError as i64 as u64
                }
                _ => 0, // nothing yet — poll again later
            }
        }
        op::SOCKET_CLOSE => {
            let Some(stack) = net_stack() else {
                return AbiStatus::Unsupported as i64 as u64;
            };
            let ok = stack.tcp_release(req.a1 as usize);
            tcp_progress(stack);
            ok as u8 as u64
        }
        op::SOCKET_STATE => {
            let Some(stack) = net_stack() else {
                return 0;
            };
            tcp_progress(stack);
            matches!(
                stack.tcp_state(req.a1 as usize),
                orbita_net::tcp_state::TcpState::Established
                    | orbita_net::tcp_state::TcpState::CloseWait
            ) as u64
        }
        op::SOCKET_TCP_POLL | op::SOCKET_UDP_POLL => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            tcp_progress(stack);
            let ready = if nr == op::SOCKET_TCP_POLL {
                if stack.tcp_reset(req.a1 as usize) { return (-(AbiStatus::ConnectionReset as i64)) as u64; }
            if stack.tcp_timed_out(req.a1 as usize) { return (-(AbiStatus::TimedOut as i64)) as u64; }
                stack.tcp_readiness(req.a1 as usize)
            } else {
                stack.udp_readiness(req.a1 as usize)
            };
            match ready {
                Some(readiness) => u64::from(readiness.bits()),
                None => (-(AbiStatus::BadDescriptor as i64)) as u64,
            }
        }
        op::SOCKET_LISTEN => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let address = orbita_net::Ipv4Address::new([
                (req.a1 >> 24) as u8,
                (req.a1 >> 16) as u8,
                (req.a1 >> 8) as u8,
                req.a1 as u8,
            ]);
            match stack.tcp_listen_at(address, req.a2 as u16) {
                Some(id) => id as u64,
                None => (-(AbiStatus::InvalidArgument as i64)) as u64,
            }
        }
        op::SOCKET_ACCEPT => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            tcp_progress(stack);
            stack.tcp_accept(req.a1 as usize).map_or(0, |id| id as u64)
        }
        op::SOCKET_PEER | op::SOCKET_LOCAL => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a4 != 0 || req.a3 < 6 || !user_range_ok(req.a2, 6) {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let address = if nr == op::SOCKET_LOCAL {
                stack.tcp_local(req.a1 as usize)
            } else {
                stack.tcp_peer(req.a1 as usize)
            };
            let Some((address, port)) = address else {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            };
            let bytes = [
                address.0[0],
                address.0[1],
                address.0[2],
                address.0[3],
                (port >> 8) as u8,
                port as u8,
            ];
            // SAFETY: a2 is a checked user range of at least six bytes.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a2 as *mut u8, 6) };
            6
        }
        op::SOCKET_UDP_BIND => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let address = orbita_net::Ipv4Address::new([
                (req.a1 >> 24) as u8,
                (req.a1 >> 16) as u8,
                (req.a1 >> 8) as u8,
                req.a1 as u8,
            ]);
            match stack.udp_bind(address, req.a2 as u16) {
                Some(id) => id as u64,
                None => (-(AbiStatus::InvalidArgument as i64)) as u64,
            }
        }
        op::SOCKET_UDP_CONNECT => {
            let Some(stack) = net_stack() else { return (-(AbiStatus::Unsupported as i64)) as u64 };
            if req.a2 > u32::MAX as u64 || req.a3 > u16::MAX as u64 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let address = orbita_net::Ipv4Address::new((req.a2 as u32).to_be_bytes());
            if stack.udp_connect(req.a1 as usize, address, req.a3 as u16) {
                0
            } else {
                (-(AbiStatus::InvalidArgument as i64)) as u64
            }
        }
        op::SOCKET_UDP_SEND => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a3 > 1472
                || (req.a3 != 0 && !user_range_ok(req.a2, req.a3))
                || (req.a4 != 0 && !user_range_ok(req.a4, 6))
            {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            // SAFETY: the nonempty payload range was validated above.
            let payload = unsafe {
                if req.a3 == 0 {
                    &[]
                } else {
                    core::slice::from_raw_parts(req.a2 as *const u8, req.a3 as usize)
                }
            };
            // A zero destination means "use the connected UDP peer", which is
            // what POSIX write(2) needs for a connected datagram socket.
            let (address, port) = if req.a4 == 0 {
                match stack.udp_peer(req.a1 as usize) {
                    Some(peer) => peer,
                    None => return (-(AbiStatus::BadDescriptor as i64)) as u64,
                }
            } else {
                // SAFETY: a4 was validated as a six-byte user range.
                let destination =
                    unsafe { core::slice::from_raw_parts(req.a4 as *const u8, 6) };
                (
                    orbita_net::Ipv4Address::new([
                        destination[0],
                        destination[1],
                        destination[2],
                        destination[3],
                    ]),
                    u16::from_be_bytes([destination[4], destination[5]]),
                )
            };
            if stack.udp_send_to(req.a1 as usize, address, port, payload) {
                tcp_progress(stack);
                req.a3
            } else {
                (-(AbiStatus::IoError as i64)) as u64
            }
        }
        op::SOCKET_UDP_RECV | op::SOCKET_UDP_PEEK => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if (req.a3 != 0 && !user_range_ok(req.a2, req.a3))
                || (req.a4 != 0 && !user_range_ok(req.a4, 6))
            {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            tcp_progress(stack);
            // SAFETY: an empty buffer uses an empty slice; a nonempty one was checked.
            let buffer = if req.a3 == 0 {
                &mut [][..]
            } else {
                unsafe { core::slice::from_raw_parts_mut(req.a2 as *mut u8, req.a3 as usize) }
            };
            let packet = if nr == op::SOCKET_UDP_PEEK {
                stack.udp_peek(req.a1 as usize, buffer)
            } else {
                stack.udp_recv(req.a1 as usize, buffer)
            };
            match packet {
                Some((count, source, port)) => {
                    if req.a4 != 0 {
                        let bytes = [
                            source.0[0], source.0[1], source.0[2], source.0[3],
                            (port >> 8) as u8, port as u8,
                        ];
                        // SAFETY: a4 is a checked six-byte user range.
                        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a4 as *mut u8, 6) };
                    }
                    count as u64
                }
                None => u64::MAX,
            }
        }
        op::SOCKET_UDP_CLOSE => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            if stack.udp_close(req.a1 as usize) {
                0
            } else {
                (-(AbiStatus::InvalidArgument as i64)) as u64
            }
        }
        op::SOCKET_SET_TTL | op::SOCKET_UDP_SET_TTL => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a2 == 0 || req.a2 > 255 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let ttl = req.a2 as u8;
            let stored = if nr == op::SOCKET_SET_TTL {
                stack.set_tcp_ttl(req.a1 as usize, ttl)
            } else {
                stack.set_udp_ttl(req.a1 as usize, ttl)
            };
            if stored { 0 } else { (-(AbiStatus::InvalidArgument as i64)) as u64 }
        }
        op::SOCKET_GET_TTL => {
            let Some(stack) = net_stack() else { return 0 };
            stack.tcp_ttl(req.a1 as usize).map_or(0, u64::from)
        }
        op::SOCKET_UDP_GET_TTL => {
            let Some(stack) = net_stack() else { return 0 };
            stack.udp_ttl(req.a1 as usize).map_or(0, u64::from)
        }
        op::SOCKET_JOIN_MULTICAST | op::SOCKET_LEAVE_MULTICAST => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a4 != 0 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            if req.a3 != 0 {
                let address = orbita_net::Ipv4Address::new([
                    (req.a3 >> 24) as u8,
                    (req.a3 >> 16) as u8,
                    (req.a3 >> 8) as u8,
                    req.a3 as u8,
                ]);
                if !stack.interfaces.iter().any(|interface| interface.address == address) {
                    return (-(AbiStatus::InvalidArgument as i64)) as u64;
                }
            }
            let group = orbita_net::Ipv4Address::new([
                (req.a2 >> 24) as u8,
                (req.a2 >> 16) as u8,
                (req.a2 >> 8) as u8,
                req.a2 as u8,
            ]);
            let changed = if nr == op::SOCKET_JOIN_MULTICAST {
                stack.join_multicast(req.a1 as usize, group)
            } else {
                stack.leave_multicast(req.a1 as usize, group)
            };
            if changed {
                0
            } else {
                (-(AbiStatus::InvalidArgument as i64)) as u64
            }
        }
        op::SOCKET_SET_MULTICAST_LOOP => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a2 > 1 {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            if stack.set_multicast_loop(req.a1 as usize, req.a2 == 1) {
                0
            } else {
                (-(AbiStatus::InvalidArgument as i64)) as u64
            }
        }
        op::SOCKET_GET_MULTICAST_LOOP => {
            let Some(stack) = net_stack() else { return 0 };
            stack.multicast_loop(req.a1 as usize).map_or(0, u64::from)
        }
        op::STDIN_READ => {
            if req.a3 != 0 || req.a4 != 0 || (req.a2 != 0 && !user_range_ok(req.a1, req.a2)) {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            let closed = CHILD_IO.lock().iter().any(|child| child.null_stdin);
            let caller = stdin_caller();
            {
                let mut input = ROOT_STDIN.lock();
                match RootStdin::route(input.as_mut(), caller, closed) {
                    Route::Closed => return STDIN_CLOSED as u64,
                    Route::Finite(source) => return match source.take_with(req.a2 as usize, |bytes| {
                        // SAFETY: user_range_ok checked the full writable range;
                        // the source is owned by the kernel and cannot alias it.
                        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), req.a1 as *mut u8, bytes.len()) };
                    }) {
                        ReadStep::EmptyRequest => 0,
                        ReadStep::Data(n) => n.get() as u64,
                        ReadStep::End => STDIN_CLOSED as u64,
                    },
                    Route::Console => {}
                }
            }
            drain_console_input();
            let mut state = CONSOLE_INPUT.lock();
            let mut copied = 0usize;
            while copied < req.a2 as usize {
                let Some(byte) = state.pop() else { break };
                // SAFETY: the destination range was checked above.
                unsafe { ptr::write((req.a1 as *mut u8).add(copied), byte) };
                copied += 1;
            }
            copied as u64
        }
        op::STDIN_PENDING => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return AbiStatus::InvalidArgument as u64;
            }
            let closed = CHILD_IO.lock().iter().any(|child| child.null_stdin);
            let caller = stdin_caller();
            {
                let mut input = ROOT_STDIN.lock();
                match RootStdin::route(input.as_mut(), caller, closed) {
                    Route::Closed => return 0,
                    Route::Finite(source) => return source.pending() as u64,
                    Route::Console => {}
                }
            }
            drain_console_input();
            CONSOLE_INPUT.lock().len() as u64
        }
        op::SOCKET_RESOLVE => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            }
            let Some(name) = (unsafe { user_text(req.a1, req.a2) }) else {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            };
            if let Ok(address) = name.parse::<core::net::Ipv4Addr>() {
                return address.to_bits() as u64;
            }
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            let (interface_addr, interface_link, interface_global6) = {
                let Some(interface) = stack.interfaces.iter().find(|interface| {
                    interface.kind == orbita_net::InterfaceKind::Ethernet && interface.up
                }) else {
                    return (-(AbiStatus::NotFound as i64)) as u64;
                };
                (
                    interface.address,
                    interface.link_local,
                    interface.ipv6_global.map(|(address, _)| address),
                )
            };
            if req.a3 != 0 {
                if req.a4 > u16::MAX as u64 {
                    return (-(AbiStatus::InvalidArgument as i64)) as u64;
                }
                let server = orbita_net::resolver::NameServer::V4(
                    orbita_net::Ipv4Address::new((req.a3 as u32).to_be_bytes()),
                    if req.a4 != 0 { req.a4 as u16 } else { 53 },
                );
                let id = DNS_QUERY_ID.fetch_add(1, Ordering::Relaxed);
                let mut records = [0u8; 64];
                let Some(details) = dns_query_one(
                    stack,
                    interface_addr,
                    interface_link,
                    interface_global6,
                    server,
                    id,
                    name,
                    orbita_net::dns::QTYPE_A,
                    &mut records,
                ) else {
                    return (-(AbiStatus::NotFound as i64)) as u64;
                };
                if let orbita_net::dns::QueryOutcome::Records { used, .. } = details.outcome {
                    if used >= 6 && records[0] == 4 {
                        return u32::from_be_bytes([
                            records[2], records[3], records[4], records[5],
                        ]) as u64;
                    }
                }
                return (-(AbiStatus::NotFound as i64)) as u64;
            }
            let mut records = alloc::vec![0u8; 512];
            match dns_query_records(name, orbita_net::dns::QTYPE_A, &mut records) {
                Some(orbita_net::dns::QueryOutcome::Records { used, .. })
                    if used >= 6 && records[0] == 4 =>
                {
                    u32::from_be_bytes([
                        records[2], records[3], records[4], records[5],
                    ]) as u64
                }
                _ => (-(AbiStatus::NotFound as i64)) as u64,
            }
        }
        op::SOCKET_RESOLVE_HOST => {
            let Some(name) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 == 0 || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let capacity = req.a4.min(1024) as usize;
            let mut records = alloc::vec![0u8; capacity];
            let Some(total) = resolve_host_records(name, &mut records) else {
                return count_error(AbiStatus::NotFound);
            };
            if total == 0 {
                return count_error(AbiStatus::NotFound);
            }
            // SAFETY: the destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, capacity) };
            out[..total].copy_from_slice(&records[..total]);
            total as u64
        }
        op::SOCKET_RESOLVE_PTR => {
            if req.a2 != 0 || req.a4 == 0 || !user_range_ok(req.a3, req.a4) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let address = orbita_net::Ipv4Address::new((req.a1 as u32).to_be_bytes());
            let mut reverse = [0u8; 64];
            let Some(reverse_len) = orbita_net::dns::reverse_name(address, &mut reverse) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Ok(reverse_name) = core::str::from_utf8(&reverse[..reverse_len]) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let capacity = req.a4.min(512) as usize;
            let mut records = alloc::vec![0u8; capacity];
            let Some(orbita_net::dns::QueryOutcome::Records { used, .. }) = dns_query_records(
                reverse_name,
                orbita_net::dns::QTYPE_PTR,
                &mut records,
            ) else {
                return count_error(AbiStatus::NotFound);
            };
            if used < 2 {
                return count_error(AbiStatus::NotFound);
            }
            let name_len = records[1] as usize;
            if used < 2 + name_len || name_len >= capacity {
                return count_error(AbiStatus::NotFound);
            }
            // SAFETY: the destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, capacity) };
            out[..name_len].copy_from_slice(&records[2..2 + name_len]);
            name_len as u64
        }
        op::SOCKET_RESOLVE_PTR6 => {
            if req.a2 != 16 || req.a4 == 0 || req.a4 > 512
                || !user_range_ok(req.a1, 16) || !user_range_ok(req.a3, req.a4)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the 16-byte input range was checked above.
            let input = unsafe { core::slice::from_raw_parts(req.a1 as *const u8, 16) };
            let mut address = [0u8; 16];
            address.copy_from_slice(input);
            let mut reverse = [0u8; 96];
            let Some(reverse_len) = orbita_net::dns::reverse_name_v6(&address, &mut reverse) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Ok(reverse_name) = core::str::from_utf8(&reverse[..reverse_len]) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let capacity = req.a4 as usize;
            let mut records = alloc::vec![0u8; capacity];
            let Some(orbita_net::dns::QueryOutcome::Records { used, .. }) =
                dns_query_records(reverse_name, orbita_net::dns::QTYPE_PTR, &mut records)
            else {
                return count_error(AbiStatus::NotFound);
            };
            if used < 2 {
                return count_error(AbiStatus::NotFound);
            }
            let name_len = records[1] as usize;
            if used < 2 + name_len || name_len >= capacity {
                return count_error(AbiStatus::NotFound);
            }
            // SAFETY: the destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, capacity) };
            out[..name_len].copy_from_slice(&records[2..2 + name_len]);
            name_len as u64
        }
        op::SOCKET_PEEK => {
            let Some(stack) = net_stack() else {
                return (-(AbiStatus::Unsupported as i64)) as u64;
            };
            if req.a3 != 0 && !user_range_ok(req.a2, req.a3) {
                return (-(AbiStatus::InvalidArgument as i64)) as u64;
            }
            tcp_progress(stack);
            // SAFETY: a nonempty destination was range checked above.
            let buffer = if req.a3 == 0 {
                &mut [][..]
            } else {
                unsafe { core::slice::from_raw_parts_mut(req.a2 as *mut u8, req.a3 as usize) }
            };
            stack.tcp_peek(req.a1 as usize, buffer) as u64
        }
        op::ACL_GET => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::NONE) {
                return error;
            }
            let entries = match fs.acl_path(path) {
                Ok(entries) => entries,
                Err(error) => return count_error(filesystem_status(error)),
            };
            let Some(entries) = entries else { return 0 };
            if req.a3 == 0 || req.a4 == 0 {
                return entries.len() as u64;
            }
            if entries.len() as u64 > req.a4 || !user_range_ok(req.a3, req.a4 * 8) {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the destination buffer was range checked above.
            let out = unsafe {
                core::slice::from_raw_parts_mut(req.a3 as *mut u8, req.a4 as usize * 8)
            };
            for (index, entry) in entries.iter().enumerate() {
                let base = index * 8;
                out[base..base + 2].copy_from_slice(&entry.tag.to_le_bytes());
                out[base + 2] = entry.permissions;
                out[base + 3] = 0;
                out[base + 4..base + 8].copy_from_slice(&entry.id.to_le_bytes());
            }
            entries.len() as u64
        }
        op::ACL_SET => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 > 64 || (req.a4 != 0 && !user_range_ok(req.a3, req.a4 * 8)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, _) = current_identity();
            if let Some(error) = access_failure(fs.check_owner_path_with_caps(path, uid, current_capabilities())) {
                return error;
            }
            if req.a4 == 0 {
                return match fs.clear_acl_path(path) {
                    Ok(()) => 0,
                    Err(error) => count_error(filesystem_status(error)),
                };
            }
            // SAFETY: a nonempty entry array was range checked above.
            let raw = unsafe {
                core::slice::from_raw_parts(req.a3 as *const u8, req.a4 as usize * 8)
            };
            let mut entries = [AclEntry::new(0, 0, 0); 64];
            for index in 0..req.a4 as usize {
                let base = index * 8;
                entries[index] = AclEntry::new(
                    u16::from_le_bytes([raw[base], raw[base + 1]]),
                    u32::from_le_bytes([
                        raw[base + 4], raw[base + 5], raw[base + 6], raw[base + 7],
                    ]),
                    raw[base + 2],
                );
            }
            match fs.set_acl_path(path, &entries[..req.a4 as usize]) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::ACL_GET_DEFAULT => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, gid) = current_identity();
            if let Some(error) = authorize_path(fs, path, uid, gid, AccessRequest::NONE) {
                return error;
            }
            let entries = match fs.default_acl_path(path) {
                Ok(entries) => entries,
                Err(error) => return count_error(filesystem_status(error)),
            };
            let Some(entries) = entries else { return 0 };
            if req.a3 == 0 || req.a4 == 0 {
                return entries.len() as u64;
            }
            if entries.len() as u64 > req.a4 || !user_range_ok(req.a3, req.a4 * 8) {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the destination buffer was range checked above.
            let out = unsafe {
                core::slice::from_raw_parts_mut(req.a3 as *mut u8, req.a4 as usize * 8)
            };
            for (index, entry) in entries.iter().enumerate() {
                let base = index * 8;
                out[base..base + 2].copy_from_slice(&entry.tag.to_le_bytes());
                out[base + 2] = entry.permissions;
                out[base + 3] = 0;
                out[base + 4..base + 8].copy_from_slice(&entry.id.to_le_bytes());
            }
            entries.len() as u64
        }
        op::ACL_SET_DEFAULT => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 > 64 || (req.a4 != 0 && !user_range_ok(req.a3, req.a4 * 8)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, _) = current_identity();
            if let Some(error) = access_failure(fs.check_owner_path_with_caps(path, uid, current_capabilities())) {
                return error;
            }
            if req.a4 == 0 {
                return match fs.clear_default_acl_path(path) {
                    Ok(()) => 0,
                    Err(error) => count_error(filesystem_status(error)),
                };
            }
            // SAFETY: a nonempty entry array was range checked above.
            let raw = unsafe {
                core::slice::from_raw_parts(req.a3 as *const u8, req.a4 as usize * 8)
            };
            let mut entries = [AclEntry::new(0, 0, 0); 64];
            for index in 0..req.a4 as usize {
                let base = index * 8;
                entries[index] = AclEntry::new(
                    u16::from_le_bytes([raw[base], raw[base + 1]]),
                    u32::from_le_bytes([
                        raw[base + 4], raw[base + 5], raw[base + 6], raw[base + 7],
                    ]),
                    raw[base + 2],
                );
            }
            match fs.set_default_acl_path(path, &entries[..req.a4 as usize]) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::CAP_GET => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 < 8 || !user_range_ok(req.a3, 8) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, _) = current_identity();
            if let Some(error) = access_failure(fs.check_owner_path_with_caps(path, uid, current_capabilities())) {
                return error;
            }
            let bits = match fs.capabilities_path(path) {
                Ok(bits) => bits,
                Err(error) => return count_error(filesystem_status(error)),
            };
            // SAFETY: the 8-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, 8) };
            out.copy_from_slice(&bits.to_le_bytes());
            8
        }
        op::CAP_SET => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 != 0 || !user_range_ok(req.a3, 8) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            if uid != 0 {
                return count_error(AbiStatus::PermissionDenied);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            // SAFETY: the 8-byte input was range checked above.
            let raw = unsafe { core::slice::from_raw_parts(req.a3 as *const u8, 8) };
            let bits = u64::from_le_bytes([
                raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
            ]);
            match fs.set_capabilities_path(path, bits) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::CAP_GET_SETS => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 < 24 || !user_range_ok(req.a3, 24) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let (uid, _) = current_identity();
            if let Some(error) = access_failure(fs.check_owner_path_with_caps(path, uid, current_capabilities())) {
                return error;
            }
            let sets = match fs.capability_sets_path(path) {
                Ok(sets) => sets,
                Err(error) => return count_error(filesystem_status(error)),
            };
            let effective = if sets.effective { sets.permitted } else { 0 };
            // SAFETY: the 24-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, 24) };
            out[0..8].copy_from_slice(&sets.permitted.to_le_bytes());
            out[8..16].copy_from_slice(&effective.to_le_bytes());
            out[16..24].copy_from_slice(&sets.inheritable.to_le_bytes());
            24
        }
        op::CAP_SET_SETS => {
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return count_error(AbiStatus::InvalidArgument);
            };
            if req.a4 < 24 || !user_range_ok(req.a3, 24) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            if uid != 0 && current_capabilities() & (1 << 31) == 0 {
                return count_error(AbiStatus::PermissionDenied);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            // SAFETY: the 24-byte input was range checked above.
            let raw = unsafe { core::slice::from_raw_parts(req.a3 as *const u8, 24) };
            let read = |at: usize| {
                u64::from_le_bytes([
                    raw[at], raw[at + 1], raw[at + 2], raw[at + 3],
                    raw[at + 4], raw[at + 5], raw[at + 6], raw[at + 7],
                ])
            };
            let sets = orbita_fs::FileCapabilitySets {
                permitted: read(0),
                inheritable: read(16),
                effective: read(8) != 0,
            };
            match fs.set_capability_sets_path(path, sets) {
                Ok(()) => 0,
                Err(error) => count_error(filesystem_status(error)),
            }
        }
        op::CAP_GET_PROC => {
            if req.a2 < 8 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, 8)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the 8-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 8) };
            out.copy_from_slice(&current_capabilities().to_le_bytes());
            8
        }
        op::CAP_SET_PROC => {
            if req.a2 != 8 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, 8)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            if uid != 0 {
                return count_error(AbiStatus::PermissionDenied);
            }
            // SAFETY: the 8-byte input was range checked above.
            let raw = unsafe { core::slice::from_raw_parts(req.a1 as *const u8, 8) };
            let bits = u64::from_le_bytes([
                raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
            ]);
            if let Some(startup) = STARTUP.lock().as_mut() {
                startup.capabilities = bits;
                startup.effective_capabilities = bits;
                startup.ambient_capabilities &= bits & startup.inheritable_capabilities;
            }
            0
        }
        op::CAP_GET_PROC_SETS => {
            if req.a2 < 24 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, 24)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (permitted, effective, inheritable) = STARTUP
                .lock()
                .as_ref()
                .map_or((0, 0, 0), |start| {
                    (start.capabilities, start.effective_capabilities,
                     start.inheritable_capabilities)
                });
            // SAFETY: the 24-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 24) };
            out[0..8].copy_from_slice(&permitted.to_le_bytes());
            out[8..16].copy_from_slice(&effective.to_le_bytes());
            out[16..24].copy_from_slice(&inheritable.to_le_bytes());
            24
        }
        op::CAP_SET_PROC_SETS => {
            if req.a2 < 24 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, 24)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            // SAFETY: the 24-byte input was range checked above.
            let raw = unsafe { core::slice::from_raw_parts(req.a1 as *const u8, 24) };
            let read = |at: usize| {
                u64::from_le_bytes([
                    raw[at], raw[at + 1], raw[at + 2], raw[at + 3],
                    raw[at + 4], raw[at + 5], raw[at + 6], raw[at + 7],
                ])
            };
            let permitted = read(0);
            let effective = read(8);
            let inheritable = read(16);
            let (uid, _) = current_identity();
            let mut startup = STARTUP.lock();
            let Some(startup) = startup.as_mut() else {
                return count_error(AbiStatus::Unsupported);
            };
            match startup.replace_capability_sets(permitted, effective, inheritable, uid == 0) {
                Ok(()) => 0,
                Err(orbita_process::startup::CapabilityError::Invalid) => {
                    count_error(AbiStatus::InvalidArgument)
                }
                Err(orbita_process::startup::CapabilityError::PermissionDenied) => {
                    count_error(AbiStatus::PermissionDenied)
                }
            }
        }
        op::CAP_GET_BOUNDING | op::CAP_GET_AMBIENT => {
            if req.a2 < 8 || req.a3 != 0 || req.a4 != 0 || !user_range_ok(req.a1, 8) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let bits = STARTUP.lock().as_ref().map_or(0, |start| {
                if nr == op::CAP_GET_BOUNDING {
                    start.bounding_capabilities
                } else {
                    start.ambient_capabilities
                }
            });
            // SAFETY: the 8-byte destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 8) };
            out.copy_from_slice(&bits.to_le_bytes());
            8
        }
        op::CAP_DROP_BOUNDING | op::CAP_AMBIENT_RAISE | op::CAP_AMBIENT_LOWER => {
            if req.a1 > 63 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let (uid, _) = current_identity();
            let mut startup = STARTUP.lock();
            let Some(startup) = startup.as_mut() else {
                return count_error(AbiStatus::Unsupported);
            };
            let capability = req.a1 as u32;
            let result = if nr == op::CAP_DROP_BOUNDING {
                startup.drop_bounding_capability(capability, uid == 0)
            } else if nr == op::CAP_AMBIENT_RAISE {
                startup.ambient_raise(capability)
            } else {
                startup.ambient_lower(capability)
            };
            match result {
                Ok(()) => 0,
                Err(orbita_process::startup::CapabilityError::Invalid) => {
                    count_error(AbiStatus::InvalidArgument)
                }
                Err(orbita_process::startup::CapabilityError::PermissionDenied) => {
                    count_error(AbiStatus::PermissionDenied)
                }
            }
        }
        op::CAP_AMBIENT_CLEAR => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if let Some(startup) = STARTUP.lock().as_mut() {
                startup.ambient_clear();
            }
            0
        }
        op::PIPE_CREATE => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let owner = STARTUP.lock().as_ref().map(|start| start.pid).unwrap_or(0);
            match pipe_create(owner) {
                Some(id) => id as u64,
                None => count_error(AbiStatus::DescriptorLimit),
            }
        }
        op::PIPE_READ => {
            if req.a4 != 0 || (req.a3 != 0 && !user_range_ok(req.a2, req.a3)) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let buffer = unsafe {
                core::slice::from_raw_parts_mut(req.a2 as *mut u8, req.a3 as usize)
            };
            match pipe_read(req.a1 as u32, buffer) {
                Ok(count) => {
                    if count != 0 { crate::scheduler::pipe_progress(); }
                    count as u64
                }
                Err(AbiStatus::Busy) if RING3_EXEC.load(Ordering::Relaxed) => {
                    if crate::scheduler::signal_pending_deliverable() {
                        return count_error(AbiStatus::Interrupted);
                    }
                    if crate::scheduler::block_current(nr, a1) { 0 } else { count_error(AbiStatus::Busy) }
                }
                Err(status) => count_error(status),
            }
        }
        op::PIPE_WRITE => {
            if !user_range_ok(req.a2, req.a3) {
                return count_error(AbiStatus::InvalidArgument);
            }
            let data = unsafe {
                core::slice::from_raw_parts(req.a2 as *const u8, req.a3 as usize)
            };
            match pipe_write(req.a1 as u32, data) {
                Ok(count) => {
                    if count != 0 { crate::scheduler::pipe_progress(); }
                    count as u64
                }
                Err(AbiStatus::Busy) if RING3_EXEC.load(Ordering::Relaxed) => {
                    if crate::scheduler::signal_pending_deliverable() {
                        return count_error(AbiStatus::Interrupted);
                    }
                    if crate::scheduler::block_current(nr, a1) { 0 } else { count_error(AbiStatus::Busy) }
                }
                Err(status) => count_error(status),
            }
        }
        op::PIPE_CLOSE => {
            if req.a2 > 1 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            match pipe_close(req.a1 as u32, req.a2 == 1) {
                AbiStatus::Ok => {
                    crate::scheduler::pipe_progress();
                    0
                }
                status => count_error(status),
            }
        }
        op::PIPE_STATUS => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            match pipe_status(req.a1 as u32) {
                Ok(bits) => bits,
                Err(status) => count_error(status),
            }
        }
        op::PROCESS_CLONE_SELFTEST => {
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if !orbita_mm::persistent_frames_ready() {
                return 0;
            }
            let Some(source) = crate::paging_setup::current_user_pml4() else {
                return 0;
            };
            // In a fork descendant the current APP pages can be private.
            // Keep the live CR3 for both the source read and the comparison.
            let source = if RING3_EXEC.load(Ordering::Relaxed) {
                orbita_arch_x86_64::cpu::read_cr3()
            } else {
                source
            };
            let mut frames = CloneFrames { frames: Vec::new() };
            let layout = orbita_mm::paging::UserSpaceLayout {
                base: crate::paging_setup::APP_REGION_BASE,
                size: crate::paging_setup::APP_REGION_SIZE as u64,
            };
            let mut ok = 0u64;
            if let Some(clone) = orbita_mm::paging::clone_user_address_space(
                &mut frames,
                source,
                layout,
                &IdentityAppMemory,
            ) {
                ok = 1;
                let mut source_bytes = [0u8; 4096];
                let pages = layout.size / 4096;
                for page in 0..pages {
                    let virt = layout.base + page * 4096;
                    let Some(phys) = clone_translate(&frames, clone, virt) else {
                        ok = 0;
                        break;
                    };
                    // SAFETY: source and clone are mapped RAM frames.
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            virt as *const u8,
                            source_bytes.as_mut_ptr(),
                            4096,
                        );
                    }
                    let Some(cloned_frame) = frames.frame(phys) else {
                        ok = 0;
                        break;
                    };
                    let cloned_bytes = unsafe {
                        core::slice::from_raw_parts(
                            cloned_frame.as_ptr() as *const u8,
                            4096,
                        )
                    };
                    if cloned_bytes != source_bytes {
                        ok = 0;
                        break;
                    }
                }
            }
            frames.release();
            ok
        }
        op::PROCESS_WAIT => {
            use orbita_process::process_model::{WCONTINUED, WNOHANG, WUNTRACED};
            if req.a2 & !u64::from(WNOHANG | WUNTRACED | WCONTINUED) != 0
                || req.a4 != 0 || !user_range_ok(req.a3, 4)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let selector = req.a1 as i32;
            let options = req.a2 as u32;
            let event = take_child(live_pid(), selector).inspect(|&(pid, _)| {
                crate::scheduler::reap(pid);
            }).or_else(|| crate::scheduler::take_change(selector, options));
            if let Some((pid, status)) = event {
                // No scheduler lock remains held: this copy may fault on COW.
                let out = unsafe { core::slice::from_raw_parts_mut(req.a3 as *mut u8, 4) };
                out.copy_from_slice(&status.to_le_bytes());
                return pid as u64;
            }
            if !crate::scheduler::has_live_child(selector) {
                return count_error(AbiStatus::NotFound);
            }
            if options & WNOHANG != 0 {
                return 0;
            }
            if crate::scheduler::signal_pending_deliverable() {
                return count_error(AbiStatus::Interrupted);
            }
            if crate::scheduler::block_current(nr, a1) {
                return 0;
            }
            count_error(AbiStatus::Busy)
        }
        op::NET_IPV6_LINK_LOCAL => {
            if req.a2 < 16 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, req.a2)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else {
                return count_error(AbiStatus::Unsupported);
            };
            let Some(address) = stack.ipv6_link_local() else {
                return 0;
            };
            // SAFETY: the caller destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 16) };
            out.copy_from_slice(&address.octets());
            1
        }
        op::NET_IPV6_GLOBAL => {
            if req.a2 < 16 || req.a3 != 0 || req.a4 != 0
                || !user_range_ok(req.a1, req.a2)
            {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else {
                return count_error(AbiStatus::Unsupported);
            };
            let Some(address) = stack.ipv6_global() else { return 0 };
            // SAFETY: the caller destination was range checked above.
            let out = unsafe { core::slice::from_raw_parts_mut(req.a1 as *mut u8, 16) };
            out.copy_from_slice(&address.octets());
            1
        }
        op::NET_IPV6_ROUTER_SOLICIT => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            let Some(stack) = net_stack() else {
                return count_error(AbiStatus::Unsupported);
            };
            if stack.router_solicit() { 1 } else { 0 }
        }
        op::PROCESS_SIGNAL_ENTRY => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            match crate::scheduler::register_signal_entry(req.a1, req.a2) {
                Ok(()) => 0,
                Err(status) => count_error(status),
            }
        }
        op::PROCESS_SIGNAL_RETURN => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            match crate::scheduler::signal_return() {
                Ok(()) => 0,
                Err(status) => count_error(status),
            }
        }
        op::PROCESS_ALARM => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            match crate::scheduler::set_alarm(req.a1) {
                Ok(previous) => previous,
                Err(status) => count_error(status),
            }
        }
        op::PROCESS_PPID..=op::PROCESS_MASK => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            if req.a4 != 0 && !(nr == op::PROCESS_POLICY && req.a4 == 1) {
                return count_error(AbiStatus::InvalidArgument);
            }
            crate::scheduler::control(nr, req.a1, req.a2, req.a3, req.a4).unwrap_or_else(count_error)
        }
        op::EXIT | op::PROCESS_SIGNAL_EXIT => {
            let signal = if nr == op::PROCESS_SIGNAL_EXIT {
                if !(1..32).contains(&req.a1) || !RING3_EXEC.load(Ordering::Relaxed) {
                    return count_error(AbiStatus::InvalidArgument);
                }
                req.a1 as u32
            } else { 0 };
            let code = if signal == 0 { req.a1 as i32 } else { 128 + signal as i32 };
            if RING3_EXEC.load(Ordering::Relaxed) {
                match crate::scheduler::exit_current(code, signal) {
                    crate::scheduler::ExitOutcome::Switched => {
                        orbita_platform::log_line_fmt(format_args!(
                            "[app] child exit code={code} (cooperative switch)"
                        ));
                        return 0;
                    }
                    crate::scheduler::ExitOutcome::Root(result) => finish_native(result),
                }
            } else {
                REPORTED_EXIT.store(i64::from(code), Ordering::Relaxed);
            }
            0
        }
        op::PROCESS_EXEC => {
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            let Some(fs) = abi_fs() else {
                return count_error(AbiStatus::Unsupported);
            };
            let invalid = count_error(AbiStatus::InvalidArgument);
            if req.a2 == 0 || req.a2 > 4096 || req.a4 > LAUNCH_MAX as u64 {
                return invalid;
            }
            // SAFETY: bounded, checked user range in the running process.
            let Some(path) = (unsafe { user_text(req.a1, req.a2) }) else {
                return invalid;
            };
            let package = match fs.read_file_path(path) {
                Ok(bytes) => bytes,
                Err(_) => return count_error(AbiStatus::NotFound),
            };
            let Ok(executable) = orbita_process::format::OrbExec::parse(&package) else {
                return invalid;
            };
            if !user_range_ok(req.a3, req.a4) {
                return invalid;
            }
            // SAFETY: checked user range; decode copies into owned vectors.
            let packet = unsafe {
                core::slice::from_raw_parts(req.a3 as *const u8, req.a4 as usize)
            };
            let Ok((mut startup, _io)) = Startup::decode_launch(packet) else {
                return invalid;
            };
            let Ok(cwd) = core::str::from_utf8(&startup.cwd) else {
                return invalid;
            };
            match fs.stat_path(cwd) {
                Ok(metadata) if metadata.is_directory() => {}
                Ok(_) => return invalid,
                Err(err) => return count_error(filesystem_status(err)),
            }
            // POSIX exec preserves identity, inheritable, bounding and
            // ambient sets; per-file capabilities and set-id bits are
            // re-applied with the privileged-file ambient rule.
            let current = STARTUP.lock().clone();
            if let Some(cur) = current {
                startup.uid = cur.uid;
                startup.gid = cur.gid;
                startup.real_uid = cur.real_uid;
                startup.real_gid = cur.real_gid;
                startup.saved_uid = cur.saved_uid;
                startup.saved_gid = cur.saved_gid;
                startup.capabilities = 0;
                startup.effective_capabilities = 0;
                startup.inheritable_capabilities = cur.inheritable_capabilities;
                startup.bounding_capabilities = cur.bounding_capabilities;
                startup.ambient_capabilities = cur.ambient_capabilities;
            }
            let sets = fs.capability_sets_path(path).unwrap_or(orbita_fs::FileCapabilitySets {
                permitted: 0,
                inheritable: 0,
                effective: false,
            });
            let metadata = fs.stat_path(path).ok();
            let mode = metadata.as_ref().map_or(0, |m| u32::from(m.permissions.0));
            let privileged = mode & 0o6000 != 0 || sets.permitted != 0 || sets.inheritable != 0;
            if let Some(metadata) = metadata {
                startup.apply_setid(metadata.uid, metadata.gid, mode);
            }
            startup.apply_exec_capabilities(
                sets.permitted,
                sets.inheritable,
                sets.effective,
                privileged,
            );
            // Validate before dropping old mappings, then load into zero-backed APP.
            let entry = match load_elf_image(executable.payload(), true) {
                Ok(entry) => entry,
                Err(LoadError::UnsupportedExec) => return count_error(AbiStatus::Unsupported),
                Err(_) => return count_error(AbiStatus::IoError),
            };
            REPORTED_EXIT.store(NO_EXIT, Ordering::Relaxed);
            match crate::scheduler::exec_current(entry, USER_STACK_TOP, startup) {
                Ok(()) => 0,
                Err(status) => count_error(status),
            }
        }
        op::PROCESS_FORK => {
            if req.a1 != 0 || req.a2 != 0 || req.a3 != 0 || req.a4 != 0 {
                return count_error(AbiStatus::InvalidArgument);
            }
            if !RING3_EXEC.load(Ordering::Relaxed) {
                return count_error(AbiStatus::Unsupported);
            }
            match crate::scheduler::fork_current() {
                Ok(pid) => pid,
                Err(status) => count_error(status),
            }
        }
        _ => AbiStatus::Unsupported as i64 as u64,
    }
}

/// Copies `text` into the request buffer (`a1` = ptr, `a2` = cap):
/// returns the needed length on probe, the copied length when it fits.
fn fill_text_buf(text: &str, req: &orbita_abi::SyscallReq) -> u64 {
    if req.a1 == 0 {
        return text.len() as u64;
    }
    if !user_range_ok(req.a1, req.a2) || text.len() as u64 > req.a2 {
        return AbiStatus::BufferTooSmall as i64 as u64;
    }
    // SAFETY: validated user-range buffer of a2 bytes.
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), req.a1 as *mut u8, text.len()) };
    text.len() as u64
}

/// Formats a duration in whole milliseconds (host-side helper reuse).
pub(crate) fn _unused_duration_helper(d: Duration) -> String {
    format!("{}ms", d.as_millis())
}


mod background;
pub(crate) use background::{start_background, poll_background, job_status, sync_window};
