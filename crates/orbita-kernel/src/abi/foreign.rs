//! Direct x86-64 processes. The input file is consulted only while
//! installing the image. No loader, runtime process or SDK dispatcher shares
//! the launched program's user address space.
pub(crate) mod android;
#[cfg(any(feature = "test-source-plan", feature = "embedded-source"))]
pub(crate) mod source;
pub(super) mod desktop;
pub(crate) use desktop::wall_ns as file_clock;
#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) use desktop::private_fault_owner;
mod dialog;
#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
mod source_io;
#[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
mod reader_root;
#[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
mod reader_admission;
#[cfg(feature = "command-root")]
mod v2_root;
#[cfg(feature = "command-fixed")]
mod v2_fixed;
#[cfg(feature = "command-stack")]
mod v2_stack;
#[cfg(feature = "v8-runtime")]
mod resident;
#[cfg(feature = "v8-runtime")]
pub(super) use resident::Resident;

use super::{CloneFrames, NATIVE_EXECUTIONS, RING3_EXEC, StartupGuard};
use crate::{paging_setup, scheduler};
use alloc::{string::String, sync::Arc, vec::Vec};
use core::{
    arch::x86_64::__cpuid,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};
use orbita_abi::{SyscallReq, context, nr};
use orbita_arch_x86_64::{
    cpu, msr,
    syscall::{self, ResumeFrame},
    user_timer,
};
use orbita_compat::{
    Platform,
    native::{self, Action, AddressSpace, Console, Host, Program, STACK_SIZE},
};
use orbita_mm::paging::{PageTableMapper, Virt};
use orbita_process::{
    linux::{self, Change, Heap, Linux, Next},
    startup::Startup,
};
use spin::Mutex;

const _: () = assert!(
    native::LOW == context::FIXED_BASE
        && native::END == context::FIXED_END
        && native::BASE == context::MAP_BASE
        && native::PAGE == orbita_mm::PAGE_SIZE as u64
);

const EFER: u32 = 0xc0000080;
const FS_BASE: u32 = 0xc0000100;
const GS_BASE: u32 = 0xc0000101;
const NXE: u64 = 1 << 11;
// A foreground command owns the desktop thread. Do not let an unresponsive
// CPU-only program permanently block the user interface.
const FOREGROUND_MS: u64 = 15_000;

struct Memory {
    #[cfg(feature = "command-stack")]
    stack_pages: Option<v2_stack::Pages>,
    #[cfg(feature = "test-win-bss")]
    bss: Option<v2_stack::Bss>,
    #[cfg(feature = "test-v2-commit-profile")]
    data_commits: Option<DataCommits>,
    fixed: AddressSpace,
    heap: Heap,
    windows: native::WinHeap,
    root: u64,
}

#[cfg(feature = "test-v2-commit-profile")]
#[derive(Default)]
struct DataCommits {
    batches: u64,
    pages: u64,
    combined: u64,
}

impl Memory {
    fn allows(&self, address: u64, len: usize, write: bool) -> bool {
        let allowed = self.fixed.allows(address, len, write)
            || self.heap.allows(address, len, write)
            || self.windows.allows(address, len);
        #[cfg(feature = "command-stack")]
        let allowed = allowed && self.prepare_stack(address, len);
        allowed
    }

    fn pages(&mut self, nr: u64, args: [u64; 6]) -> Action {
        let root = self.root;
        let mut valid = true;
        let mut apply = |change, addr, len, prot| {
            // A failed multi-chunk commit may attempt to release earlier
            // chunks. If ownership has changed, only root teardown is safe.
            #[cfg(feature = "test-v2-commit-profile")]
            if !valid && self.data_commits.is_some()
                && (cpu::read_cr3() != root || !scheduler::direct_context(root)
                    || !scheduler::owns_context(root))
            {
                return false;
            }
            let op = match change {
                Change::Commit => context::COMMIT,
                Change::Protect => context::PROTECT,
                Change::Release => context::RELEASE,
                Change::Clear => {
                    // SAFETY: Heap has validated all writable anonymous pages.
                    // No thread of this stopped root executes on another CPU.
                    unsafe { ptr::write_bytes(addr as *mut u8, 0, len as usize) };
                    return true;
                }
            };
            let request = SyscallReq {
                nr: nr::USER_PAGES,
                a1: op,
                a2: addr,
                a3: len,
                a4: prot,
                ret: 0,
            };
            #[cfg(feature = "test-v2-commit-profile")]
            let applied = if let Some(stats) = &mut self.data_commits
                && change == Change::Commit && (1..=3).contains(&prot)
            {
                match scheduler::commit_console_data(root, request) {
                    None => return false,
                    Some(scheduler::ConsoleSeal::Stop) => {
                        valid = false;
                        return false;
                    }
                    Some(seal) => {
                        stats.batches += 1;
                        stats.pages += len / native::PAGE;
                        if seal == scheduler::ConsoleSeal::Complete {
                            stats.combined += 1;
                            return true;
                        }
                        Some(())
                    }
                }
            } else {
                console_pages(root, request)
            };
            #[cfg(not(feature = "test-v2-commit-profile"))]
            let applied = console_pages(root, request);
            if applied.is_none() {
                return false;
            }
            if prot != 0 {
                if PageTableMapper::new(root)
                    .deny_execute(&mut CloneFrames::new(), Virt(addr), len)
                    .is_none()
                {
                    // A partially applied protection change must never return
                    // to the process. end_root reclaims even unreported pages.
                    valid = false;
                    return false;
                }
                // SAFETY: same CR3 under the process gate. Invalidate the NX
                // leaves before any thread in this root becomes runnable.
                unsafe { paging_setup::switch_cr3(root) };
            }
            true
        };
        // Relocations are performed by the static C library at process
        // startup. Only permit a one-way transition from writable to RO.
        let [addr, len, rights, ..] = args;
        let size = len.checked_next_multiple_of(native::PAGE).unwrap_or(0);
        let value = if nr == 10 && rights == 1 && self.fixed.seal(addr, size) {
            let mut cursor = addr;
            while cursor < addr + size {
                let count = (addr + size - cursor).min(context::MAP_CHUNK);
                if !apply(Change::Protect, cursor, count, 1) {
                    return Action::Exit(139);
                }
                cursor += count;
            }
            0
        } else {
            self.heap.syscall(nr, args, apply)
        };
        if valid {
            Action::Resume(value)
        } else {
            Action::Exit(139)
        }
    }
}

impl linux::Memory for Memory {
    fn read(&self, addr: u64, len: usize) -> Option<&[u8]> {
        Host::read(self, addr, len)
    }
    fn writable(&self, addr: u64, len: usize) -> bool {
        self.allows(addr, len, true)
    }
    fn write(&mut self, addr: u64, data: &[u8]) -> bool {
        Host::write(self, addr, data)
    }
    fn now(&self) -> u64 {
        self.nanos()
    }
    fn file_clock_ns(&self) -> Option<u64> {
        Host::unix_nanos(self)
    }
}
impl Host for Memory {
    fn allocate(&mut self, length: u64) -> Option<u64> {
        let root = self.root;
        self.windows.allocate(length, |base, length| {
            if map(root, base, length, 0, &[], 3).is_err() {
                return false;
            }
            // SAFETY: this is the current blocked private root. Flush all
            // newly installed NX leaves before any user-mode return.
            unsafe { paging_setup::switch_cr3(root) };
            true
        })
    }

    fn query_windows(&self, address: u64) -> Result<native::WinRegion, orbita_compat::Error> {
        self.windows.query(&self.fixed, address)
    }

    fn reserve_windows(&mut self, length: u64) -> Option<u64> {
        self.windows.reserve(length)
    }

    fn commit_windows(&mut self, address: u64, length: u64) -> Result<u64, orbita_compat::Error> {
        let root = self.root;
        let mut changed = false;
        let base = self.windows.commit(address, length, |at, size| {
            changed = true;
            map(root, at, size, 0, &[], 3).is_ok()
        })?;
        if changed {
            // SAFETY: this blocked private root owns every newly mapped
            // interval. One invalidation covers all gaps in the request.
            unsafe { paging_setup::switch_cr3(root) };
        }
        Ok(base)
    }

    fn release(&mut self, address: u64) -> bool {
        self.windows.release(address, |base, length| {
            let mut cursor = 0;
            while cursor < length {
                let part = (length - cursor).min(context::MAP_CHUNK);
                if scheduler::user_pages(SyscallReq {
                    nr: nr::USER_PAGES,
                    a1: context::RELEASE,
                    a2: base + cursor,
                    a3: part,
                    a4: 0,
                    ret: 0,
                })
                .is_none()
                {
                    return false;
                }
                cursor += part;
            }
            true
        })
    }

    fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
        self.allows(address, length, false).then(|| {
            // SAFETY: BSP trap with IF masked, no sibling running, pinned
            // mapping plan for this CR3. Memory and all pages outlive the loan.
            unsafe { core::slice::from_raw_parts(address as *const u8, length) }
        })
    }

    fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
        if !self.allows(address, bytes.len(), true) {
            return false;
        }
        // SAFETY: a private mapped writable range, stopped root. The source
        // belongs to the kernel, never to the interrupted user context.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len()) };
        true
    }

    fn processors(&self) -> Option<(u32, u32)> {
        // x86-64 requires CPUID.1. Processor indices are logical slots,
        // independent of the local APIC IDs or the CPUID package limit.
        Some((orbita_arch_x86_64::smp_ap::online_cores(), __cpuid(1).eax))
    }

    fn nanos(&self) -> u64 {
        (crate::gui::now_s() * 1_000_000_000.0) as u64
    }

    fn unix(&self) -> Option<u64> {
        crate::gui::unix_time()
    }

    fn unix_nanos(&self) -> Option<u64> {
        desktop::wall_ns().or_else(|| self.unix()?.checked_mul(1_000_000_000))
    }

    fn random(&mut self, bytes: &mut [u8]) -> bool {
        random(bytes)
    }
}

fn random(bytes: &mut [u8]) -> bool {
    #[cfg(target_os = "uefi")]
    {
        getrandom::getrandom(bytes).is_ok()
    }
    #[cfg(not(target_os = "uefi"))]
    {
        let _ = bytes;
        false
    }
}

#[cfg(feature = "v8-runtime")]
enum Role {
    Program,
    Document(orbita_process::worker::WorkerBudget, linux::Document),
    Script,
}

struct Process {
    root: u64,
    platform: Platform,
    console: Console,
    linux: Option<Linux<ResumeFrame>>,
    peak_threads: usize,
    unknown: u32,
    memory: Memory,
    calls: u64,
    deadline: u64,
    exit: Option<i32>,
    question: Option<alloc::boxed::Box<(orbita_compat::Message, ResumeFrame)>>,
    callbacks: Option<alloc::boxed::Box<native::Callbacks<ResumeFrame>>>,
    #[cfg(feature = "v8-runtime")]
    role: Role,
    #[cfg(all(feature = "web-online-trace", feature = "v8-runtime"))]
    vm_events: Option<u8>,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
// The syscall trampoline returns the dispatcher's RAX, not the argument to
// finish_ring3. This BSP-only marker distinguishes a handoff from an exit.
static FILE_REQUEST: AtomicBool = AtomicBool::new(false);
static PROCESS: Mutex<Option<Process>> = Mutex::new(None);

fn stop(process: &mut Process, status: i32) {
    process.exit = Some(status);
    syscall::finish_ring3(status as u64);
}

// Only resume a stopped user in its current root. Initial entry, root changes
// and restoration from a saved process still request an unconditional switch.
fn resume_console(process: &Process, frame: &ResumeFrame) -> bool {
    if frame.cr3 != process.root || process.memory.root != process.root {
        return false;
    }
    // SAFETY: the BSP owns this stopped private root with interrupts off.
    // Fresh stack groups and Win64 heap mappings have already been
    // invalidated by commit_stack and Memory::allocate respectively. The
    // trampoline checks the installed CR3 before retaining translations.
    unsafe { syscall::request_context_switch(frame) };
    true
}

fn snapshot(frame: ResumeFrame) -> linux::Frame<ResumeFrame> {
    linux::Frame {
        registers: frame,
        sp: frame.rsp,
        value: frame.rax,
        // SAFETY: this is the current BSP's stopped user thread.
        fs: unsafe { msr::read(FS_BASE) },
        retry: false,
    }
}

fn resume(process: &mut Process, decision: Next<ResumeFrame>) {
    match decision {
        Next::Exit(code) => stop(process, code),
        Next::Resume(thread) => {
            let mut frame = thread.registers;
            frame.rax = thread.value;
            frame.rsp = thread.sp;
            if thread.retry {
                // All waiters were captured at a two-byte SYSCALL instruction.
                let Some(ip) = frame.rip.checked_sub(2) else {
                    stop(process, 139);
                    return;
                };
                frame.rip = ip;
            }
            if frame.cr3 != process.root
                || frame.rip >= 1 << 47
                || frame.rsp >= 1 << 47
                || thread.fs >= 1 << 47
            {
                stop(process, 139);
                return;
            }
            // SAFETY: no AP can run this root. New TLS pointers are validated
            // by the process and every page-table change has been flushed.
            unsafe {
                msr::write(FS_BASE, thread.fs);
                syscall::request_context_switch(&frame);
            }
        }
    }
}

/// Service a timer interrupt only while a direct process owns the BSP.
pub(crate) fn tick() -> bool {
    if desktop::stop(context::TIMER) || android::tick() {
        return true;
    }
    if !ACTIVE.load(Ordering::Relaxed) {
        return false;
    }
    let mut slot = PROCESS.lock();
    let process = slot.as_mut().expect("active console");
    #[cfg(feature = "v8-runtime")]
    if let Role::Document(budget, _) = &mut process.role {
        // Leave the periodic timer enabled. Short slices may continue in
        // this root without parking the process for an entire frame.
        if !budget.tick(super::monotonic_ms()) {
            return true;
        }
        // The BSP desktop scheduler collects the complete register frame.
        // No root or userspace pointer is shared across documents.
        syscall::request_switch(&syscall::captured_frame());
        syscall::finish_ring3(0);
        return true;
    }
    if super::monotonic_ms() >= process.deadline {
        stop(process, 124);
    } else if let Some(linux) = &mut process.linux
        && linux.thread_count() > 1
    {
        let frame = snapshot(syscall::captured_frame());
        let next = linux.tick(frame, process.memory.nanos());
        resume(process, next);
    }
    true
}

/// Consume the whole syscall while this ABI is active, even for an unknown
/// number. Never reinterpret its registers as a native SDK request.
pub(super) fn dispatch(number: u64) -> bool {
    if desktop::syscall(number) || android::dispatch() {
        return true;
    }
    if !ACTIVE.load(Ordering::Relaxed) {
        return false;
    }
    let frame = syscall::captured_frame();
    let mut slot = PROCESS.lock();
    let process = slot.as_mut().expect("active console");
    // IRET must be able to restore the captured frame. User address faults
    // should happen at CPL3, never in the kernel return instruction.
    if frame.cr3 != process.root || frame.rsp >= 1 << 47 || frame.rip >= 1 << 47 {
        stop(process, 139);
        return true;
    }
    process.calls += 1;
    #[cfg(feature = "v8-runtime")]
    if !matches!(process.role, Role::Program) && resident::intercept(process, frame) {
        return true;
    }
    if process.callbacks.is_some() && dialog::dispatch(process, frame) {
        return true;
    }
    let file = match process.platform {
        Platform::Linux => process.linux.as_ref().is_some_and(|linux| {
            linux.desktop_call(frame.rax, frame.rdi)
        }),
        Platform::Windows => process.console.desktop_call(frame.rax, frame.rip, frame.r10),
    };
    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    let file = file || process.console.desktop_disk_request(frame.rax);
    if file {
        // The borrowed volume lives only on execute's suspended owner stack.
        FILE_REQUEST.store(true, Ordering::Relaxed);
        syscall::finish_ring3(0);
        return true;
    }
    let action = match process.platform {
        Platform::Linux => {
            let args = [
                frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9,
            ];
            if process.linux.is_none() {
                // Reviewed commands have only their three private pipes and
                // anonymous data. No descriptors, cwd, threads or SDK calls.
                let [a, _, prot, flags, fd, offset] = args;
                let mapping = frame.rax == 11
                    || (frame.rax == 9
                        && a == 0
                        && prot == 3
                        && flags == 0x22
                        && matches!(fd, 0 | 0xffff_ffff | u64::MAX)
                        && offset == 0);
                if mapping && process.console.allows_anonymous_memory() {
                    process.memory.pages(frame.rax, args)
                } else {
                    process.console.linux(&mut process.memory, frame.rax, args)
                }
            } else {
                let linux = process.linux.as_mut().expect("Linux ABI");
                if matches!(frame.rax, 9..=12 | 28) {
                    linux_pages(process, frame.rax, args)
                } else if let Some(next) =
                    linux.syscall(&mut process.memory, snapshot(frame), frame.rax, args)
                {
                    process.peak_threads = process.peak_threads.max(linux.thread_count());
                    resume(process, next);
                    return true;
                } else {
                    let mut args = args;
                    if matches!(frame.rax, 0 | 1 | 20) {
                        // Preserve the destination across dup2 and never
                        // fall back to the old channel after close.
                        args[0] = linux.console_channel(args[0]).unwrap_or(u64::MAX);
                    }
                    linux_service(process, frame.rax, args)
                }
            }
        }
        Platform::Windows => process.console.windows(
            &mut process.memory,
            frame.rax,
            frame.rip,
            frame.rsp,
            [frame.r10, frame.rdx, frame.r8, frame.r9],
        ),
    };
    // Distinguish a real system fill from an application falling back to
    // the clock. Never log the output, a buffer address or a procedure name.
    #[cfg(feature = "test-kit")]
    if process.platform == Platform::Windows && process.calls <= 64
        && process.console.windows_import(frame.rax) == Some(native::WinCall::SystemRandom)
    {
        orbita_platform::log_line_fmt(format_args!(
            "win32: random call={} ok={}",
            process.calls, matches!(action, Action::Resume(1))
        ));
    }
    finish_action(process, frame, action)
}

fn linux_pages(process: &mut Process, number: u64, args: [u64; 6]) -> Action {
    let action = process.memory.pages(number, args);
    #[cfg(all(feature = "web-online-trace", feature = "v8-runtime"))]
    if let Some(bits) = &mut process.vm_events {
        *bits |= resident::memory_event(number, args[0], action);
    }
    action
}

fn linux_service(process: &mut Process, number: u64, args: [u64; 6]) -> Action {
    let action = process.console.linux(&mut process.memory, number, args);
    if action == Action::Resume(-38i64 as u64) {
        if cfg!(feature = "test-kit") && process.unknown < 8 {
            orbita_platform::log_line_fmt(format_args!(
                "native: unsupported syscall nr={}",
                number
            ));
        }
        process.unknown = process.unknown.saturating_add(1);
    }
    action
}

fn finish_action(process: &mut Process, mut frame: ResumeFrame, action: Action) -> bool {
    // Every successful PE32 import returns to the checked IA-32 RET.
    // Unknown ordinal/PC pairs are stopped by Console before this frame
    // can ever be scheduled or retained for an open dialog.
    frame.code32 = u64::from(process.console.ia32());
    if !process.memory.windows.valid() {
        stop(process, 139);
        return true;
    }
    match action {
        Action::Exit(126) if process.platform == Platform::Windows => {
            #[cfg(feature = "test-kit")]
            if let Some(name) = process.console.rejected_import(frame.rax) {
                orbita_platform::log_line_fmt(format_args!(
                    "native: Windows rejected service={name}"
                ));
            }
            if let Some(message) = process.console.question() {
                process.question = Some(alloc::boxed::Box::new((message, frame)));
            }
            stop(process, 126);
        }
        Action::Exit(status) => stop(process, status),
        Action::Resume(value) => {
            (frame.rax, frame.rdx) = process.console.result_registers(frame.rax, value, frame.rdx);
            if !resume_console(process, &frame) {
                stop(process, 139);
            }
        }
    }
    true
}

struct Root {
    efer: u64,
    fs: u64,
    gs: u64,
    #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-root"))]
    direct: Option<orbita_mm::paging::DirectRoot>,
}

impl Root {
    fn capture() -> Self {
        // SAFETY: the foreground execution gate serializes entry on the BSP.
        // NXE is enabled before setting any NX leaf. The guard handles early
        // errors, normal exit, timeout, and the fault-kill trampoline.
        unsafe {
            let saved = Root {
                efer: msr::read(EFER),
                fs: msr::read(FS_BASE),
                gs: msr::read(GS_BASE),
                #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-root"))]
                direct: None,
            };
            msr::write(EFER, saved.efer | NXE);
            msr::write(FS_BASE, 0);
            msr::write(GS_BASE, 0);
            saved
        }
    }

    fn open(root: u64, entry: u64, stack: u64, startup: Startup) -> Result<Self, &'static str> {
        let guard = Self::capture();
        if !paging_setup::enter_user_address_space() || cpu::read_cr3() != root {
            return Err("run: cannot enter user address space");
        }
        RING3_EXEC.store(true, Ordering::Relaxed);
        scheduler::begin_root(root, entry, stack, startup);
        if !scheduler::owns_context(root) {
            return Err("run: cannot reserve private process");
        }
        Ok(guard)
    }

    /// Decide once, before switching. A failed private activation must not
    /// re-enter an SDK root or attempt to execute the program a second time.
    fn console(
        source: u64, entry: u64, stack: u64, startup: Startup, private_reader: bool,
        #[cfg(feature = "command-root")] client: Option<v2_root::Layout>,
    ) -> Result<(Self, u64), &'static str> {
        #[cfg(feature = "command-root")]
        if client.is_some() {
            return Self::private(source, entry, stack, startup);
        }
        match private_reader {
            #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-source"))]
            true => Self::private(source, entry, stack, startup),
            _ => Ok((Self::open(source, entry, stack, startup)?, source)),
        }
    }

    #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-root"))]
    fn private(source: u64, entry: u64, stack: u64, startup: Startup)
        -> Result<(Self, u64), &'static str>
    {
        use orbita_mm::paging::{DirectRoot, UserSpaceLayout};
        if paging_setup::current_user_pml4() != Some(source)
            || !paging_setup::kernel_root_active()
            || cpu::read_cr3() == source
        {
            return Err("run: inactive direct source required");
        }
        let layout = UserSpaceLayout {
            base: paging_setup::APP_REGION_BASE,
            size: paging_setup::APP_REGION_SIZE as u64,
        };
        let memory = CloneFrames::new();
        let direct = DirectRoot::new(&memory, source, layout)
            .ok_or("run: cannot allocate direct root")?;
        let root = direct.address();
        if direct.layout() != layout || !direct.validate(&memory) {
            direct.release();
            return Err("run: invalid direct root");
        }
        // Install the owner before switching. Every subsequent failure,
        // including stack/image allocation and user faults, uses Root::drop.
        let mut guard = Self::capture();
        guard.direct = Some(direct);
        // SAFETY: the gate holds the BSP, the checked private root retains
        // the kernel identity map and denies the entire SDK window to CPL3.
        unsafe { paging_setup::switch_cr3(root) };
        if cpu::read_cr3() != root {
            return Err("run: cannot enter direct root");
        }
        RING3_EXEC.store(true, Ordering::Relaxed);
        scheduler::begin_private_root(guard.direct.as_ref().unwrap(), entry, stack, startup);
        if !scheduler::owns_context(root) || !scheduler::direct_context(root) {
            return Err("run: cannot reserve direct process");
        }
        Ok((guard, root))
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        user_timer::stop();
        ACTIVE.store(false, Ordering::Relaxed);
        PROCESS.lock().take();
        RING3_EXEC.store(false, Ordering::Relaxed);
        paging_setup::restore_kernel_address_space();
        #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-root"))]
        if let Some(direct) = &self.direct {
            assert!(paging_setup::kernel_root_active() && cpu::read_cr3() != direct.address());
        }
        scheduler::end_root();
        #[cfg(any(feature = "test-source-direct-root", feature = "desktop-source-reader-root", feature = "command-root"))]
        if let Some(direct) = self.direct.take() {
            // The stopped heap detached sparse pages and any fixed
            // overlay before ownership of these three tables ends.
            direct.release();
        }
        // SAFETY: all NX mappings belonged to the now detached root.
        // Restore the BSP exactly as it was before entering the program.
        unsafe {
            msr::write(FS_BASE, self.fs);
            msr::write(GS_BASE, self.gs);
            msr::write(EFER, self.efer);
        }
    }
}

// The direct root has NXE set. Keep even the writable initialization
// stage non-executable before publishing final RX permissions.
#[inline]
fn console_pages(_root: u64, req: SyscallReq) -> Option<()> {
    #[cfg(feature = "command-root")]
    if scheduler::direct_context(_root) {
        if cpu::read_cr3() != _root {
            return None;
        }
        let fixed_image = (native::LOW..native::END).contains(&req.a2);
        return scheduler::isolated_pages(req, fixed_image);
    }
    scheduler::user_pages(req)
}

fn map(
    root: u64,
    address: u64,
    len: u64,
    offset: u64,
    data: &[u8],
    prot: u64,
) -> Result<(), &'static str> {
    if offset
        .checked_add(data.len() as u64)
        .is_none_or(|n| n > len)
        || !matches!(prot, 1 | 3 | 5)
    {
        return Err("run: invalid initial mapping");
    }
    #[cfg(feature = "test-source-prefix")]
    if offset != 0 && address >= native::BASE {
        if cpu::read_cr3() != root {
            return Err("run: unexpected process root");
        }
        return scheduler::commit_shifted_image(address, len, prot as u32, offset, data)
            .ok_or("run: invalid or unavailable private image span");
    }
    if offset == 0 && address >= native::BASE {
        // These roots already have NXE enabled. Populate the physical
        // frames once, then publish the final rights directly. Splitting
        // at PT boundaries keeps table frames out of the image batch.
        if cpu::read_cr3() != root {
            return Err("run: unexpected process root");
        }
        let chunks = orbita_mm::paging::sparse::image_chunks(address, len, data)
            .ok_or("run: invalid sparse region")?;
        for (at, bytes, part) in chunks {
            scheduler::commit_image(at, bytes, prot as u32, part)
                .ok_or("run: private memory unavailable")?;
        }
        return Ok(());
    }
    let pages = |op, rights| {
        let mut done = 0;
        while done < len {
            let count = (len - done).min(context::MAP_CHUNK);
            console_pages(root, SyscallReq {
                nr: nr::USER_PAGES,
                a1: op,
                a2: address + done,
                a3: count,
                a4: rights,
                ret: 0,
            })
            .ok_or("run: private memory unavailable")?;
            done += count;
        }
        Ok::<(), &'static str>(())
    };
    pages(context::COMMIT, 3)?;
    // SAFETY: fresh, zeroed, writable mappings. Only the initialized bytes
    // are copied from the kernel-owned snapshot, within the checked extent.
    unsafe { ptr::copy_nonoverlapping(data.as_ptr(), (address + offset) as *mut u8, data.len()) };
    if prot != 3 {
        pages(context::PROTECT, prot)?;
    }
    if prot & 4 == 0 {
        PageTableMapper::new(root)
            .deny_execute(&mut CloneFrames::new(), Virt(address), len)
            .ok_or("run: cannot protect data")?;
    }
    Ok(())
}

fn install(
    root: u64,
    program: &Program<'_>,
    stack: &native::Stack,
    stack_bytes: u64,
    #[cfg(feature = "test-win-bss")] bss: Option<&v2_stack::Bss>,
) -> Result<ResumeFrame, &'static str> {
    // Only the typed direct root has a verified supervisor-only APP
    // mapping from creation. Commands in an SDK root still seal all PTEs.
    if !scheduler::direct_context(root) {
        PageTableMapper::new(root)
            .hide_user_pages(
                &mut CloneFrames::new(),
                Virt(orbita_abi::APP_BASE),
                orbita_abi::APP_END - orbita_abi::APP_BASE,
            )
            .ok_or("run: cannot isolate application memory")?;
    }
    for r in program.regions() {
        let (offset, data) = r.initial();
        #[cfg(feature = "test-win-bss")]
        if let Some(section) = bss {
            let skip = section.skip(r.address());
            if skip != 0 {
                if skip > r.length() || offset != 0 || !data.is_empty() || r.rights() != 3 {
                    return Err("run: invalid zero section");
                }
                if skip < r.length() {
                    map(root, r.address() + skip, r.length() - skip, 0, &[], 3)?;
                }
                continue;
            }
        }
        map(
            root,
            r.address(),
            r.length(),
            offset,
            data,
            r.rights().into(),
        )?;
    }
    if !program.imports().is_empty() {
        map(root, program.gate_base(), native::PAGE, 0, &program.gates(), 5)?;
    }
    install_stack(root, program, stack, stack_bytes)
}

fn install_stack(
    root: u64,
    program: &Program<'_>,
    stack: &native::Stack,
    stack_bytes: u64,
) -> Result<ResumeFrame, &'static str> {
    let base = program.stack_base();
    if base == native::STACK_BASE {
        // The x64 stack fits in one PT. Populate its suffix while the
        // frames are private and publish with the final RW + NX rights.
        const _: () = assert!(
            STACK_SIZE == orbita_mm::paging::sparse::LIMIT
                && native::STACK_BASE.is_multiple_of(STACK_SIZE)
        );
        if cpu::read_cr3() != root
            || stack_bytes == 0
            || stack_bytes > STACK_SIZE
            || !stack_bytes.is_multiple_of(native::PAGE)
            || stack.data().len() as u64 > stack_bytes
            || stack.pointer().checked_add(stack.data().len() as u64) != Some(base + STACK_SIZE)
        {
            return Err("run: invalid initial stack");
        }
        scheduler::commit_stack(base + STACK_SIZE - stack_bytes, stack_bytes, stack.data())
            .ok_or("run: private memory unavailable")?;
    } else {
        if stack_bytes != STACK_SIZE {
            return Err("run: invalid initial stack");
        }
        map(root, base, STACK_SIZE, stack.pointer() - base, stack.data(), 3)?;
    }
    Ok(initial_frame(root, program, stack))
}

fn initial_frame(root: u64, program: &Program<'_>, stack: &native::Stack) -> ResumeFrame {
    let mut frame = ResumeFrame::zeroed();
    frame.cr3 = root;
    frame.rip = program.entry();
    frame.code32 = u64::from(program.ia32());
    frame.rsp = stack.pointer();
    frame.rflags = 0x202;
    frame.fpu = context::Registers::default().fpu;
    frame
}

/// The caller selects privileges explicitly. A missing file or task must
/// never silently turn a normal program into a different kind of process.
enum Origin<'a> {
    Command {
        image: Arc<Vec<u8>>,
        home: &'a str,
        files: Option<orbita_fs::DesktopFiles<'a>>,
    },
    Reviewed(&'a orbita_compat::Task),
    #[cfg(any(feature = "test-source-plan", feature = "embedded-source"))]
    Reader(source::Input, &'a mut [u64; 2]),
    #[cfg(feature = "v8-runtime")]
    Script,
}

mod launch_records;
pub(crate) use launch_records::LaunchRecords;
use launch_records::{console_line, launch_record};

pub(crate) fn launch<'a>(
    image: native::image::ConsoleImage<'_>,
    startup: Startup,
    home: &'a str,
    stdin: Option<Arc<Vec<u8>>>,
    files: Option<orbita_fs::DesktopFiles<'a>>,
    records: Option<&mut LaunchRecords>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    let origin = Origin::Command { image: image.version(), home, files };
    foreground(image, startup, origin, stdin, records)
}

/// A terminal script has just the three standard streams. Never mount a
/// filesystem or issue a document capability to this foreground process.
#[cfg(feature = "v8-runtime")]
pub(super) fn javascript(
    image: native::image::ConsoleImage<'_>,
    startup: Startup,
    input: Arc<Vec<u8>>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    if image.program().platform() != Platform::Linux || !image.program().imports().is_empty() {
        return Err("js: expected a standalone worker".into());
    }
    foreground(image, startup, Origin::Script, Some(input), None)
}

fn foreground(
    image: native::image::ConsoleImage<'_>,
    startup: Startup,
    origin: Origin<'_>,
    stdin: Option<Arc<Vec<u8>>>,
    mut records: Option<&mut LaunchRecords>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    let kind = if cfg!(feature = "test-kit") && image.version().starts_with(b"MZ") {
        "PE32+"
    } else if cfg!(feature = "test-source-plan") && !image.version().starts_with(b"ORBIMG") {
        "source"
    } else {
        "ORBIMG"
    };
    if cfg!(feature = "test-kit") {
        launch_record(records.as_deref_mut(), format_args!(
            "native: {kind} console bytes={} regions={}",
            image.version().len(),
            image.program().regions().len()
        ));
    }
    let (status, console) = execute(image.program(), startup, origin, None, stdin, records.as_deref_mut())?
        .ok_or("run: unexpected window interaction")?;
    let (stdout, stderr) = console.into_streams();
    if cfg!(feature = "test-kit") {
        console_line(records.as_deref(), format_args!(
            "native: {kind} streams stdout={} stderr={}", stdout.len(), stderr.len()
        ));
    }
    Ok(orbita_shell::ConsoleOutput { status, stdout, stderr })
}

/// An approved snapshot uses the same native ring-3 entry as a file command.
/// A failed native launch never retries user code in another execution path.
pub(crate) fn reviewed(
    task: &orbita_compat::Task,
) -> Result<orbita_compat::Output, orbita_compat::Error> {
    if let Some(image) = task.native_ia32() {
        let program = image?;
        let answer = if program.imports().iter().any(|call| call.message_box()) {
            task.begin_dialog::<dialog::Pause>()?
        } else {
            None
        };
        return run_task(task, &program, answer);
    }
    if let Some(window) = task.native_window() {
        let program = window?;
        let answer = task.begin_dialog::<dialog::Pause>()?;
        return run_task(task, &program, answer);
    }
    let program = task.native_program().ok_or(orbita_compat::Error::Architecture)??;
    run_task(task, &program, None)
}

fn run_task(
    task: &orbita_compat::Task,
    program: &Program<'_>,
    answer: Option<dialog::Answer>,
) -> Result<orbita_compat::Output, orbita_compat::Error> {
    use orbita_compat::Error;
    if program.regions().iter().map(|r| r.length()).sum::<u64>() > orbita_compat::MAX_IMAGE as u64 {
        return Err(Error::Limit);
    }
    let mut startup = Startup::new(
        task.name(),
        task.arguments().iter().skip(1).map(String::as_str),
        [],
    )
    .map_err(|_| Error::Arguments)?
    .with_identity(1000, 1000);
    startup.bounding_capabilities = 0;
    if let Some((_, state)) = &answer {
        startup.pid = state.pid;
    }
    let (status, console) = execute(program, startup, Origin::Reviewed(task), answer, None, None)
        .map_err(|reason| {
            if cfg!(feature = "test-kit") {
                orbita_platform::log_line_fmt(format_args!("native: reviewed launch failed {reason}"));
            }
            Error::Service
        })?
        .ok_or(Error::AwaitingUser)?;
    console.finish_reviewed(status)
}

fn foreground_root() -> Result<u64, String> {
    if !user_timer::available() || super::monotonic_ms() == 0 || syscall::switch_pending() {
        return Err(String::from("run: foreground preemption unavailable"));
    }
    if __cpuid(0x80000000).eax < 0x80000001 || __cpuid(0x80000001).edx & (1 << 20) == 0 {
        return Err(String::from("run: executable data protection unavailable"));
    }
    paging_setup::current_user_pml4().ok_or_else(|| "run: user address space unavailable".into())
}

/// Run an immutable command in the foreground root. The SDK reservation is
/// hidden before exposing any program bytes. The parent never reads process
/// memory after the sparse mapping guard has been released.
pub(crate) fn command(
    volume: Arc<Vec<u8>>,
    startup: Startup,
    args: &[String],
    stdin: Option<Arc<Vec<u8>>>,
    home: Option<(orbita_fs::DesktopFiles<'_>, &str)>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    let _execution = NATIVE_EXECUTIONS.begin().map_err(|_| "run: process busy")?;
    let root = foreground_root()?;
    let size = volume.len();
    let began = super::monotonic_ms();
    let command = orbita_linux_abi::runtime::console::Foreground::new(volume, FOREGROUND_MS)?;
    bundle_foreground(root, startup, command.needs_fixed(), began, size, "ORBIMG", || {
        orbita_linux_abi::runtime::console::run_checked(command, args, stdin, home)
    })
}

/// A foreground linked main never receives a disk handle. Its user-mode
/// reader has already retired and its access has been checked again.
#[cfg(any(feature = "test-source-dynamic", feature = "desktop-source-window"))]
pub(crate) fn linked(
    main: orbita_compat::native::image::source::LinkedImage<'_>,
    path: &str,
    #[cfg(not(feature = "desktop-source-window"))]
    (fs, device): (&orbita_fs::diskfs::OrbitaDiskFs, &mut crate::disk::SystemDisk),
    startup: Startup,
    args: &[String],
    stdin: Option<Arc<Vec<u8>>>,
    home: (orbita_fs::DesktopFiles<'_>, &str),
    records: &mut LaunchRecords,
) -> Result<orbita_shell::ConsoleOutput, String> {
    use orbita_linux_abi::runtime::console::linked::Linked;
    let _execution = NATIVE_EXECUTIONS.begin().map_err(|_| "run: process busy")?;
    let root = foreground_root()?;
    #[cfg(feature = "test-source-dynamic")]
    let pid = startup.pid;
    let size = main.version().len();
    let began = super::monotonic_ms();
    #[cfg(feature = "test-source-dynamic")]
    let opened = source::micros();
    #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
    let device = &mut crate::disk::LinkedReader(device);
    #[cfg(not(feature = "desktop-source-window"))]
    let command = Linked::open(main, path, fs, device, FOREGROUND_MS);
    #[cfg(feature = "desktop-source-window")]
    let command = Linked::desktop(main, path, crate::source_system::files()?, FOREGROUND_MS);
    #[cfg(feature = "test-source-dynamic")]
    let command = command.inspect_err(|_| {
        let refused = source::micros();
        records.flush();
        orbita_platform::log_line_fmt(format_args!(
            "source-linked: rejected pid={pid} stage=admission opened_us={opened} refused_us={refused}",
        ));
    });
    let command = command?;
    #[cfg(feature = "test-source-dynamic")]
    let (verified, system_bytes) = (source::micros(), command.system_bytes());
    #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
    let counts = command.disk_counts();
    #[cfg(feature = "test-source-dynamic")]
    let mut mapped = None;
    let result = bundle_foreground(root, startup, false, began, size, "linked", || {
        let result = command.run(args, stdin, home, || {
            #[cfg(feature = "test-source-dynamic")]
            { mapped = Some(source::micros()); }
        });
        records.flush();
        result
    });
    #[cfg(feature = "test-source-dynamic")]
    if let Some(mapped) = mapped {
        orbita_platform::log_line_fmt(format_args!(
            "source-linked: pid={pid} system_bytes={system_bytes} opened_us={opened} verified_us={verified} mapped_us={mapped}"
        ));
        #[cfg(all(feature = "test-source-disk", not(feature = "desktop-source-window")))]
        orbita_platform::log_line_fmt(format_args!(
            "source-disk: pid={pid} requests={} sectors={} callback_bytes={}",
            counts.requests, counts.sectors, counts.callback_bytes,
        ));
    }
    result
}

fn bundle_foreground(
    root: u64,
    startup: Startup,
    fixed_image: bool,
    began: u64,
    size: usize,
    profile: &'static str,
    run: impl FnOnce() -> Result<orbita_linux_abi::runtime::console::Output, String>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    let pid = startup.pid;
    let _startup = StartupGuard;
    #[cfg(feature = "test-sparse-tlb")]
    let tlb;
    let output = {
        // The scheduler reserves the root here. The first enter() replaces
        // these placeholders with the actual linker RIP and auxiliary stack.
        let _owner = Root::open(root, context::MAP_BASE, context::HIGH, startup)?;
        let _slice = desktop::Slice::command(root, fixed_image).ok_or("run: private command root unavailable")?;
        let result = run()?;
        #[cfg(feature = "test-sparse-tlb")]
        { tlb = scheduler::fresh_tlb(); }
        result
    };
    if cfg!(feature = "test-kit") {
        let end_us = (crate::gui::now_s() * 1_000_000.) as u64;
        orbita_platform::log_line_fmt(format_args!(
            "native: {profile} command pid={pid} bytes={size} sdk=0 network=offline exit={} calls={} timers={} enosys={} stdout={} stderr={} elapsed_ms={}",
            output.status, output.calls, output.timers, output.enosys, output.stdout.len(),
            output.stderr.len(), super::monotonic_ms().saturating_sub(began)
        ));
        orbita_platform::log_line_fmt(format_args!(
            "linux: command pid={pid} prepare_ms={} run_ms={}", output.prepare_ms, output.run_ms
        ));
        orbita_platform::log_line_fmt(format_args!(
            "native: command mapped pid={pid} prepare_us={}", output.prepare_us
        ));
        orbita_platform::log_line_fmt(format_args!(
            "native: command finished pid={pid} end_us={end_us}"
        ));
        #[cfg(feature = "test-sparse-tlb")]
        if let Some(tlb) = tlb {
            orbita_platform::log_line_fmt(format_args!("native: command sparse tlb pid={pid} {tlb}"));
        }
        #[cfg(feature = "command-pages")]
        if let Some(pages) = output.command_pages {
            orbita_platform::log_line_fmt(format_args!(
                "native: command pages pid={pid} images={} deferred={} populated={} reads={} fetches={}",
                pages.images, pages.deferred, pages.populated, pages.reads, pages.fetches
            ));
        }
        if output.local > 0 {
            orbita_platform::log_line_fmt(format_args!(
                "linux: command pid={pid} local_calls={}", output.local
            ));
        }
        for (number, count) in output.missing {
            if count > 0 {
                orbita_platform::log_line_fmt(format_args!(
                    "native: command unsupported pid={pid} syscall={number} count={count}"
                ));
            }
        }
    }
    Ok(orbita_shell::ConsoleOutput {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

// The BSP has left the user trampoline with interrupts masked. Validate the
// original frame again before any access to the live volume. An error still
// follows execute's ordinary root, timer, selector and process cleanup.
fn serve_file(root: u64, files: &mut orbita_fs::DesktopFiles<'_>) -> Result<(), u64> {
    let fault = syscall::FAULT_KILL_SENTINEL;
    if cpu::read_cr3() != root || syscall::switch_pending() {
        return Err(fault);
    }
    let mut frame = syscall::captured_frame();
    if frame.cr3 != root || frame.rip >= 1 << 47 || frame.rsp >= 1 << 47 || frame.code32 != 0 {
        return Err(fault);
    }
    let mut slot = PROCESS.lock();
    let process = slot.as_mut().ok_or(fault)?;
    if process.root != root || process.memory.root != root
        || process.exit.is_some() || process.question.is_some()
    {
        return Err(fault);
    }
    let action = match process.platform {
        Platform::Linux => {
            let linux = process.linux.as_mut().ok_or(fault)?;
            if !linux.desktop_call(frame.rax, frame.rdi) || snapshot(frame).fs >= 1 << 47 {
                return Err(fault);
            }
            let args = [frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9];
            let value = linux.desktop_syscall(&mut process.memory, frame.rax, args, files)
                .ok_or(fault)?;
            Action::Resume(value)
        }
        Platform::Windows => process.console.windows_desktop(
            &mut process.memory, frame.rax, frame.rip, frame.rsp,
            [frame.r10, frame.rdx, frame.r8, frame.r9], files,
        ),
    };
    if !process.memory.windows.valid() {
        return Err(fault);
    }
    match action {
        Action::Exit(status) => {
            process.exit = Some(status);
            Err(status as u64)
        }
        Action::Resume(value) => {
            // Only 64-bit synchronous file operations arrive here. Keep all
            // remaining registers, vector state and the thread's TLS intact.
            frame.rax = value;
            if cpu::read_cr3() != root || syscall::switch_pending() || !resume_console(process, &frame) {
                return Err(fault);
            }
            Ok(())
        }
    }
}

fn execute(
    program: &Program<'_>,
    startup: Startup,
    mut origin: Origin<'_>,
    answer: Option<dialog::Answer>,
    stdin: Option<Arc<Vec<u8>>>,
    mut records: Option<&mut LaunchRecords>,
) -> Result<Option<(i32, Console)>, String> {
    let _execution = NATIVE_EXECUTIONS.begin().map_err(|_| "run: process busy")?;
    let root = foreground_root()?;
    // Preserve the isolated source reader's compact mapping and the full
    // stack of script workers. Neither participates in v2 measurements.
    #[cfg(any(feature = "test-v2-stack-profile", feature = "command-stack", feature = "command-root"))]
    let v2_console = !program.ia32()
        && answer.is_none()
        && matches!(origin, Origin::Command { .. } | Origin::Reviewed(_))
        && !program.imports().iter().any(|call| call.interactive());
    #[cfg(feature = "test-v2-stack-profile")]
    let mark_stack = || v2_console.then(desktop::now_us);
    #[cfg(feature = "test-v2-stack-profile")]
    let setup_us = mark_stack();
    let time = super::monotonic_ms();
    #[cfg(feature = "test-source-plan")]
    let load_start = source::micros();
    let mut seed = [0; 16];
    let random = random(&mut seed).then_some(seed);
    let stack = program
        .stack(
            &startup.arguments,
            &startup.environment,
            startup.uid,
            startup.gid,
            random,
        )
        .map_err(|_| "run: invalid process arguments")?;
    // Reviewed PE and explicit commands have separate launch authorities.
    // Only ordinary noninteractive Win64 programs can opt in to both.
    #[cfg(feature = "command-root")]
    let win_root = cfg!(feature = "test-win-root")
        && program.platform() == Platform::Windows;
    #[cfg(feature = "command-root")]
    let direct_client = if v2_console
        && (matches!(origin, Origin::Command { .. })
            || (win_root && matches!(origin, Origin::Reviewed(_))))
        && !cfg!(feature = "parallel-quantum")
        && desktop::stack_bsp()
        && paging_setup::kernel_root_active()
        && scheduler::foreground_free()
    {
        if win_root {
            v2_root::select_windows(program, &startup)
        } else {
            v2_root::select(program, &startup)
        }
    } else {
        None
    };
    let pid = startup.pid;
    let mut files = match &mut origin {
        Origin::Command { files, .. } if !program.ia32() => files.take(),
        _ => None,
    };
    let reviewed = match &origin {
        Origin::Reviewed(task) => Some(*task),
        _ => None,
    };
    #[cfg(feature = "v8-runtime")]
    let role = match origin {
        Origin::Script => Role::Script,
        #[cfg(any(feature = "test-source-plan", feature = "embedded-source"))]
        Origin::Reader(..) => Role::Program,
        Origin::Command { .. } | Origin::Reviewed(_) => Role::Program,
    };
    let mut console = Console::new(program, pid, startup.uid, startup.gid);
    #[cfg(any(feature = "test-source-plan", feature = "embedded-source"))]
    let compact = if let Origin::Reader(input, sizes) = &mut origin {
        match input {
            source::Input::Command(bytes) => console.bind_source(bytes.clone()),
            #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
            source::Input::Window(bytes) => console.bind_source(bytes.clone()),
            #[cfg(any(feature = "test-source-desktop", feature = "desktop-usb-files"))]
            source::Input::Desktop(bytes) => console.bind_desktop_source(bytes.clone()),
            #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
            source::Input::Disk(file) => console.bind_desktop_disk(file.clone()),
        }.map_err(|_| "run: invalid reader input")?;
        let (space, bytes) = program.reader_address_space(&stack)
            .map_err(|_| "run: invalid reader stack")?;
        **sizes = [bytes, stack.data().len() as u64];
        Some((space, bytes))
    } else {
        None
    };
    #[cfg(not(any(feature = "test-source-plan", feature = "embedded-source")))]
    let compact: Option<(AddressSpace, u64)> = None;
    let reader = compact.is_some();
    // Only an explicit shell launch opts into command-source. A small
    // window can use the same embedded reader without changing its root.
    #[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
    let protected_reader = reader && (cfg!(feature = "desktop-source-reader-root")
        || matches!(&origin, Origin::Reader(source::Input::Command(_), _)));
    #[cfg(not(any(feature = "desktop-source-reader-root", feature = "command-source")))]
    let protected_reader = false;
    #[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
    if protected_reader && let Some((_, bytes)) = &compact {
        // Origin::Reader and reader_address_space already checked the input,
        // the borrowed RX page, its entry and the complete stack suffix.
        if answer.is_some() || stdin.is_some() || program.ia32()
            || !reader_root::eligible(&startup, program.entry(), *bytes)
        {
            return Err("run: private reader requires an idle desktop".into());
        }
    }
    // The private high-page reader has already passed reader_address_space.
    // Do not change the desktop, linked client, script or worker paths.
    #[cfg(feature = "test-source-leaves-profile")]
    let source_reader = reader
        && matches!(&origin, Origin::Reader(source::Input::Command(_), _))
        && !cfg!(feature = "parallel-quantum")
        && desktop::stack_bsp() && scheduler::foreground_free();
    #[cfg(feature = "command-stack")]
    let stack_pages = if v2_console
        && !reader
        && !cfg!(feature = "parallel-quantum")
        && desktop::stack_bsp()
    {
        Some(v2_stack::Pages::new(stack.data().len()).ok_or("run: invalid stack extent")?)
    } else {
        None
    };
    #[cfg(feature = "test-win-bss")]
    let bss = stack_pages.as_ref().and_then(|_| v2_stack::bss_plan(program));
    if let Some(input) = stdin {
        console.bind_stdin(input).map_err(|_| "run: invalid standard input")?;
    }
    if program.platform() == Platform::Windows {
        if files.is_some() {
            let cwd = core::str::from_utf8(&startup.cwd).map_err(|_| "run: invalid cwd")?;
            console.bind_windows_desktop(&stack, cwd)
        } else {
            console.bind_windows(&stack, reviewed)
        }.map_err(|_| "run: invalid Windows arguments")?;
    } else if let Some(task) = reviewed {
        console
            .bind_linux(task)
            .map_err(|_| "run: invalid reviewed input")?;
    }
    #[cfg(feature = "test-v2-files-profile")]
    let mut file_profile = None;
    let linux = if !reader && program.platform() == Platform::Linux && reviewed.is_none() {
        let name = startup
            .arguments
            .split(|b| *b == 0)
            .next()
            .unwrap_or_default();
        #[cfg(feature = "test-v2-files-profile")]
        let leader_start = mark_stack();
        let mut linux = Linux::new(pid, name, &startup.cwd);
        #[cfg(feature = "test-v2-files-profile")]
        let mount_start = mark_stack();
        if let Origin::Command { image, home, .. } = origin {
            if files.is_some() {
                linux.mount_desktop(image, startup.uid, startup.gid)?;
            } else {
                linux.mount(image, home, startup.uid, startup.gid)?;
            }
        }
        #[cfg(feature = "test-v2-files-profile")]
        if let (Some(begin), Some(mount), Some(end)) = (leader_start, mount_start, mark_stack()) {
            file_profile = Some((
                mount.saturating_sub(begin),
                end.saturating_sub(mount),
                linux.private_pending(),
            ));
        }
        Some(linux)
    } else {
        None
    };
    let _startup = StartupGuard;
    #[cfg(feature = "test-source-leaves-profile")]
    let reader_root_us = source_reader.then(source::micros);
    let (guard, root) = Root::console(
        root, program.entry(), stack.pointer(), startup,
        protected_reader || (reader && cfg!(feature = "test-source-direct-root")),
        #[cfg(feature = "command-root")]
        direct_client,
    )?;
    let stack_bytes = compact.as_ref().map_or(STACK_SIZE, |(_, bytes)| *bytes);
    #[cfg(feature = "command-stack")]
    let stack_bytes = stack_pages.as_ref().map_or(stack_bytes, v2_stack::Pages::bytes);
    #[cfg(feature = "test-v2-stack-profile")]
    let install_us = mark_stack();
    #[cfg(feature = "test-source-leaves-profile")]
    let reader_install_us = source_reader.then(source::micros);
    #[cfg(feature = "test-v2-buffers-profile")]
    if let Some(owner) = guard.direct.as_ref() {
        scheduler::begin_console_buffers(owner).ok_or("run: cannot observe private installation")?;
    }
    #[cfg(feature = "command-fixed")]
    let _fixed_shadows = if let Some(base) = direct_client.and_then(|v| v2_fixed::single(v, program)) {
        let owner = guard.direct.as_ref().ok_or("run: private console root required")?;
        Some(scheduler::prepare_console_table(owner, base)
            .ok_or("run: private console table unavailable")?)
    } else {
        None
    };
    #[cfg(feature = "test-source-leaves")]
    let mut joined = false;
    #[cfg(all(feature = "test-source-leaves-profile", not(feature = "test-source-leaves")))]
    let joined = false;
    #[cfg(feature = "test-v2-stack-extent")]
    let (mut stack_pages, mut stack_bytes) = (stack_pages, stack_bytes);
    let install_program = |stack_bytes| {
        install(
            root, program, &stack, stack_bytes,
            #[cfg(feature = "test-win-bss")]
            bss.as_ref(),
        )
    };
    #[cfg(feature = "command-image")]
    let (initial, _image_pages) = if _fixed_shadows.is_some() {
        let owner = guard.direct.as_ref().ok_or("run: private console root required")?;
        let pages = scheduler::install_console_image(owner, program)
            .ok_or("run: private console image unavailable")?;
        // Only v2_root::select's ordinary Linux x64 client can have this
        // private fixed table. Budget after image installation and before
        // attaching any stack page. A failed commit must still abort entry.
        #[cfg(feature = "test-v2-stack-extent")]
        if let Some(plan) = &mut stack_pages {
            *plan = v2_stack::Pages::for_command(stack.data().len(), scheduler::available_frames())
                .ok_or("run: invalid stack extent")?;
            stack_bytes = plan.bytes();
        }
        (install_stack(root, program, &stack, stack_bytes)?, Some(pages))
    } else {
        #[cfg(feature = "test-source-leaves")]
        let frame = if source_reader {
            let owner = guard.direct.as_ref().ok_or("run: private reader root required")?;
            scheduler::install_source_reader(owner, program, &stack, stack_bytes)
                .ok_or("run: private reader installation unavailable")?;
            joined = true;
            initial_frame(root, program, &stack)
        } else {
            install_program(stack_bytes)?
        };
        #[cfg(not(feature = "test-source-leaves"))]
        let frame = install_program(stack_bytes)?;
        (frame, None)
    };
    #[cfg(not(feature = "command-image"))]
    let initial = install_program(stack_bytes)?;
    #[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
    if protected_reader && !guard.owns_reader(root) {
        return Err("run: cannot publish private reader".into());
    }
    #[cfg(feature = "command-root")]
    if direct_client.is_some()
        && (cpu::read_cr3() != root
            || !scheduler::direct_context(root)
            || !scheduler::owns_context(root)
            || !guard.direct.as_ref().is_some_and(|owner| {
                owner.address() == root && owner.validate(&CloneFrames::new())
            }))
    {
        return Err("run: private console root lost".into());
    }
    #[cfg(feature = "test-v2-buffers-profile")]
    let buffers = if let Some(owner) = guard.direct.as_ref() {
        Some(scheduler::finish_console_buffers(owner).ok_or("run: private installation lost")?)
    } else {
        None
    };
    #[cfg(feature = "test-v2-stack-profile")]
    let installed_us = mark_stack();
    #[cfg(feature = "test-source-leaves-profile")]
    let reader_installed_us = source_reader.then(source::micros);
    let start = super::monotonic_ms();
    let (state, frame) = if let Some(answer) = answer {
        dialog::restore(root, answer)?
    } else {
        (
            Process {
                root,
                platform: program.platform(),
                console,
                linux,
                peak_threads: 1,
                unknown: 0,
                memory: Memory {
                    #[cfg(feature = "command-stack")]
                    stack_pages,
                    #[cfg(feature = "test-win-bss")]
                    bss,
                    #[cfg(feature = "test-v2-commit-profile")]
                    data_commits: direct_client.map(|_| DataCommits::default()),
                    fixed: compact.map_or_else(|| program.address_space(), |(space, _)| space),
                    heap: Heap::default(),
                    windows: native::WinHeap::for_program(program),
                    root,
                },
                calls: 0,
                deadline: start.saturating_add(FOREGROUND_MS),
                exit: None,
                question: None,
                callbacks: if program.imports().contains(&native::WinCall::Modal) {
                    let owner = reviewed.ok_or("run: no dialog owner")?;
                    let callbacks = program.callbacks(owner).map_err(|_| "run: invalid Windows form")?;
                    Some(alloc::boxed::Box::new(callbacks))
                } else {
                    None
                },
                #[cfg(feature = "v8-runtime")]
                role,
                #[cfg(all(feature = "web-online-trace", feature = "v8-runtime"))]
                vm_events: None,
            },
            initial,
        )
    };
    #[cfg(feature = "command-stack")]
    let parent_active = syscall::ring3_active();
    #[cfg(feature = "command-stack")]
    let ticket = state.memory.stack_pages.as_ref().map(|_| v2_stack::arm(root)).transpose()?;
    #[cfg(feature = "test-win-bss")]
    if let Some(section) = &state.memory.bss {
        ticket.as_ref().ok_or("run: missing private data owner")?.bind_bss(section);
    }
    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    let range_reader = state.console.desktop_disk_request(0);
    *PROCESS.lock() = Some(state);
    ACTIVE.store(true, Ordering::Relaxed);
    // A full switch also flushes the TLB after the final NX changes and
    // restores only the checked initial or previously suspended user frame.
    syscall::request_switch(&frame);
    // SAFETY: only this foreground process owns the BSP. Revoke the
    // selector before another task, including while waiting for a dialog.
    let mode = program.ia32().then(|| unsafe { orbita_arch_x86_64::gdt::enter_user32() });
    if let Some(teb) = program.thread_environment() {
        // SAFETY: only the single-threaded Win64 console profile can carry
        // this fixed, mapped user TEB. The synchronous BSP root owns GS
        // through every syscall and restores it even on a fault or timeout.
        unsafe { msr::write(GS_BASE, teb) };
    }
    FILE_REQUEST.store(false, Ordering::Relaxed);
    #[cfg(feature = "test-v2-stack-profile")]
    let ready_us = mark_stack();
    #[cfg(feature = "test-source-plan")]
    let first_enter = source::micros();
    let result = loop {
        // SAFETY: all image pages have final protections. Initial and resumed
        // entries restore only the checked pending frame on this private BSP root.
        let result = unsafe { syscall::enter_ring3(frame.rip, frame.rsp) };
        #[cfg(feature = "command-stack")]
        if let Some(offset) = ticket.as_ref().and_then(|t| t.take()) {
            if result != 0 || syscall::ring3_active() != parent_active || !v2_stack::retry(root, offset) {
                break syscall::FAULT_KILL_SENTINEL;
            }
            continue;
        }
        // Only the owning BSP can set the flag, and interrupts stay masked
        // through the next entry. No locked exchange is needed on this path.
        if !FILE_REQUEST.load(Ordering::Relaxed) || result == syscall::FAULT_KILL_SENTINEL {
            break result;
        }
        FILE_REQUEST.store(false, Ordering::Relaxed);
        #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
        if range_reader {
            if let Err(status) = source_io::serve(
                root,
                #[cfg(feature = "desktop-source-reader-root")]
                &guard,
            ) {
                break status;
            }
            continue;
        }
        let Some(view) = files.as_mut() else {
            break syscall::FAULT_KILL_SENTINEL;
        };
        if let Err(status) = serve_file(root, view) {
            break status;
        }
    };
    #[cfg(feature = "command-stack")]
    drop(ticket);
    drop(mode);
    ACTIVE.store(false, Ordering::Relaxed);
    let process = PROCESS.lock().take().expect("console return");
    #[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
    if protected_reader && (process.root != root || process.memory.root != root || !guard.owns_reader(root)) {
        return Err("run: private reader lost its address space".into());
    }
    let end = super::monotonic_ms();
    // Faults, interrupted dialogs and missing exits keep the original
    // synchronous path. A nonzero process exit is a valid terminal result.
    #[cfg(feature = "test-source-return")]
    if !reader && result != syscall::FAULT_KILL_SENTINEL
        && process.exit.is_some() && process.question.is_none()
        && let Some(queue) = records.as_deref_mut()
    {
        queue.after_exit();
    }
    #[cfg(feature = "test-v2-brk-profile")]
    if v2_console && process.linux.is_some() {
        let (pages, bytes, reserved) = process.memory.heap.ledger_usage();
        console_line(records.as_deref(), format_args!(
            "v2-brk: pid={pid} pages={pages} bytes={bytes} capacity={reserved} split={}",
            u8::from(cfg!(feature = "test-v2-brk")),
        ));
    }
    #[cfg(feature = "test-v2-stack-profile")]
    if let (Some(setup_us), Some(install_us), Some(installed_us), Some(ready_us)) =
        (setup_us, install_us, installed_us, ready_us)
    {
        #[cfg(feature = "command-stack")]
        let (committed, faults) = process.memory.stack_pages.as_ref()
            .map_or((STACK_SIZE, 0), |s| (s.bytes(), s.faults()));
        #[cfg(not(feature = "command-stack"))]
        let (committed, faults) = (STACK_SIZE, 0);
        console_line(records.as_deref(), format_args!(
            "v2-stack: pid={pid} initial_bytes={stack_bytes} committed_bytes={committed} faults={faults} install_us={} setup_us={}",
            installed_us.saturating_sub(install_us), ready_us.saturating_sub(setup_us)
        ));
        #[cfg(feature = "test-win-bss")]
        if let Some(section) = &process.memory.bss {
            let (bytes, initial, resident, misses) = section.profile();
            console_line(records.as_deref(), format_args!(
                "win32-bss: pid={pid} bytes={bytes} initial_bytes={initial} committed_bytes={resident} faults={misses}"
            ));
        }
        #[cfg(feature = "command-root")]
        if let Some(layout) = direct_client {
            console_line(records.as_deref(), format_args!(
                "v2-root: pid={pid} tables={} supervisor_2m={} fixed={}",
                orbita_mm::paging::DirectRoot::TABLE_COUNT,
                paging_setup::APP_REGION_SIZE as u64 / orbita_mm::paging::PAGE_SIZE_2M,
                u8::from(layout == v2_root::Layout::Fixed),
            ));
            #[cfg(feature = "command-fixed")]
            if let Some(shadows) = _fixed_shadows {
                console_line(records.as_deref(), format_args!(
                    "v2-fixed: pid={pid} tables=1 shadows={shadows}"
                ));
                #[cfg(feature = "command-image")]
                if let Some(pages) = _image_pages {
                    // Excludes table attachment and the independent stack.
                    console_line(records.as_deref(), format_args!(
                        "v2-image: pid={pid} regions={} pages={pages} image_flushes=1",
                        program.regions().len(),
                    ));
                }
            }
        }
    }
    #[cfg(feature = "test-v2-files-profile")]
    if let (Some((leader_us, mount_us, deferred)), Some(linux)) = (file_profile, &process.linux) {
        // Existing launch records include the terminal handoff. Never
        // print paths, identities, file data or messages from the program.
        console_line(records.as_deref(), format_args!(
            "v2-files: pid={pid} leader_us={leader_us} mount_us={mount_us} deferred={} pending={}",
            u8::from(deferred), u8::from(linux.private_pending()),
        ));
    }
    if cfg!(feature = "test-kit") && program.ia32() {
        orbita_platform::log_line_fmt(format_args!(
            "native: PE32 ring3 pid={pid} imports={} calls={}", program.imports().len(), process.calls
        ));
    }
    #[cfg(feature = "test-v2-commit-profile")]
    if let Some(stats) = &process.memory.data_commits {
        console_line(records.as_deref(), format_args!(
            "v2-commit: pid={pid} batches={} pages={} combined={}",
            stats.batches, stats.pages, stats.combined,
        ));
    }
    if process.question.is_some() && result != syscall::FAULT_KILL_SENTINEL {
        let task = reviewed.ok_or("run: no dialog owner")?;
        dialog::park(task, program, pid, process, end)?;
        return Ok(None);
    }
    drop(guard);
    let status = if result == syscall::FAULT_KILL_SENTINEL {
        139
    } else {
        process.exit.ok_or("run: process did not exit")?
    };
    #[cfg(any(feature = "desktop-source-reader-root", feature = "command-source"))]
    if protected_reader {
        // The selected client cannot be admitted until all private tables
        // have been retired and the kernel has regained its foreground slot.
        if !reader_root::idle() {
            return Err("run: private reader did not retire".into());
        }
        #[cfg(all(feature = "desktop-source-reader-root", feature = "desktop-usb-profile"))]
        if status == 0 && let Some(queue) = records.as_deref_mut() {
            queue.private_reader = Some(pid);
        }
    }
    // A real command has returned. Drain its reader and header before
    // emitting the command's own completion. Never delay fault handling.
    let trace = cfg!(feature = "test-source-plan") || records.is_none();
    if !reader && let Some(queued) = records.as_deref_mut() {
        queued.flush();
        if !queued.is_deferred() {
            records = None;
        }
    }
    if trace {
        launch_record(records.as_deref_mut(), format_args!(
            "native: {:?} ring3 pid={pid} calls={} exit={status} load_ms={} run_ms={} peak_threads={} unknown={}",
            process.platform,
            process.calls,
            start.saturating_sub(time),
            end.saturating_sub(start),
            process.peak_threads,
            process.unknown,
        ));
    }
    #[cfg(feature = "test-source-plan")]
    launch_record(records.as_deref_mut(), format_args!(
        "native: console entry pid={pid} reader={reader} prepare_us={} entering_us={first_enter}",
        first_enter.saturating_sub(load_start),
    ));
    #[cfg(feature = "test-v2-buffers-profile")]
    if let Some(buffers) = buffers {
        launch_record(records.as_deref_mut(), format_args!(
            "v2-buffers: pid={pid} {buffers}"
        ));
    }
    #[cfg(feature = "test-source-leaves-profile")]
    if let (Some(begin), Some(install), Some(end)) =
        (reader_root_us, reader_install_us, reader_installed_us)
    {
        launch_record(records.as_deref_mut(), format_args!(
            "source-leaves: pid={pid} joined={} root_us={} install_us={}",
            u8::from(joined), install.saturating_sub(begin), end.saturating_sub(install),
        ));
    }
    #[cfg(feature = "test-source-prefix")]
    if !reader && program.platform() == Platform::Linux {
        // Measure after the program stops. The ordinary image path has no
        // prefixed sparse regions and never emits this marker.
        let mut spans = 0;
        let mut pages = 0;
        let mut initialized = 0;
        for r in program.regions() {
            let (prefix, bytes) = r.initial();
            if prefix != 0 && r.address() >= native::BASE {
                spans += 1;
                pages += r.length() / native::PAGE;
                initialized += bytes.len();
            }
        }
        if spans != 0 {
            console_line(records.as_deref(), format_args!(
                "source-prefix: pid={pid} spans={spans} pages={pages} initialized_bytes={initialized}",
            ));
        }
    }
    Ok(Some((status, process.console)))
}
