//! Direct x86-64 console processes. The input file is consulted only while
//! installing the image. No loader, runtime process or SDK dispatcher shares
//! the launched program's user address space.
use super::{CloneFrames, NATIVE_EXECUTIONS, RING3_EXEC, StartupGuard};
use crate::{paging_setup, scheduler};
use alloc::string::String;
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
    native::{self, Action, AddressSpace, Console, Host, Program, STACK_BASE, STACK_SIZE},
};
use orbita_mm::paging::{PageTableMapper, Virt};
use orbita_process::startup::Startup;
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

struct Memory(AddressSpace);
impl Host for Memory {
    fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
        self.0.allows(address, length, false).then(|| {
            // SAFETY: BSP trap with IF masked, no user threads, immutable
            // mapping plan for this CR3. Memory and all pages outlive the loan.
            unsafe { core::slice::from_raw_parts(address as *const u8, length) }
        })
    }

    fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
        if !self.0.allows(address, bytes.len(), true) {
            return false;
        }
        // SAFETY: a private mapped writable range, stopped root. The source
        // belongs to the kernel, never to the interrupted user context.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len()) };
        true
    }

    fn nanos(&self) -> u64 {
        (crate::gui::now_s() * 1_000_000_000.0) as u64
    }

    fn unix(&self) -> Option<u64> {
        crate::gui::unix_time()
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

struct Process {
    root: u64,
    platform: Platform,
    console: Console,
    memory: Memory,
    calls: u64,
    deadline: u64,
    exit: Option<i32>,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static PROCESS: Mutex<Option<Process>> = Mutex::new(None);

fn stop(process: &mut Process, status: i32) {
    process.exit = Some(status);
    syscall::finish_ring3(status as u64);
}

/// Service a timer interrupt only while a direct process owns the BSP.
pub(crate) fn tick() -> bool {
    if !ACTIVE.load(Ordering::Relaxed) {
        return false;
    }
    let mut slot = PROCESS.lock();
    let process = slot.as_mut().expect("active console");
    if super::monotonic_ms() >= process.deadline {
        stop(process, 124);
    }
    true
}

/// Consume the whole syscall while this ABI is active, even for an unknown
/// number. Never reinterpret its registers as a native SDK request.
pub(super) fn dispatch() -> bool {
    if !ACTIVE.load(Ordering::Relaxed) {
        return false;
    }
    let mut frame = syscall::captured_frame();
    let mut slot = PROCESS.lock();
    let process = slot.as_mut().expect("active console");
    // IRET must be able to restore the captured frame. User address faults
    // should happen at CPL3, never in the kernel return instruction.
    if frame.cr3 != process.root || frame.rsp >= 1 << 47 || frame.rip >= 1 << 47 {
        stop(process, 139);
        return true;
    }
    process.calls += 1;
    let action = match process.platform {
        Platform::Linux => process.console.linux(
            &mut process.memory,
            frame.rax,
            [
                frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9,
            ],
        ),
        Platform::Windows => process.console.windows(
            &mut process.memory,
            frame.rax,
            frame.rip,
            frame.rsp,
            [frame.r10, frame.rdx, frame.r8, frame.r9],
        ),
    };
    match action {
        Action::Exit(status) => stop(process, status),
        Action::Resume(value) => {
            frame.rax = value;
            // SAFETY: same pinned private root on the BSP, interrupts off.
            // No service above changes a page table or schedules a thread.
            unsafe { syscall::request_context_switch(&frame) };
        }
    }
    true
}

struct Root {
    efer: u64,
    fs: u64,
    gs: u64,
}

impl Drop for Root {
    fn drop(&mut self) {
        user_timer::stop();
        ACTIVE.store(false, Ordering::Relaxed);
        PROCESS.lock().take();
        RING3_EXEC.store(false, Ordering::Relaxed);
        paging_setup::restore_kernel_address_space();
        scheduler::end_root();
        // SAFETY: all NX mappings belonged to the now detached root.
        // Restore the BSP exactly as it was before entering the program.
        unsafe {
            msr::write(FS_BASE, self.fs);
            msr::write(GS_BASE, self.gs);
            msr::write(EFER, self.efer);
        }
    }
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
    let pages = |op, rights| {
        let mut done = 0;
        while done < len {
            let count = (len - done).min(context::MAP_CHUNK);
            scheduler::user_pages(SyscallReq {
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

pub(crate) fn launch(program: &Program<'_>, startup: Startup) -> Result<(i32, String), String> {
    let _execution = NATIVE_EXECUTIONS.begin().map_err(|_| "run: process busy")?;
    if !user_timer::available() || super::monotonic_ms() == 0 || syscall::switch_pending() {
        return Err(String::from("run: foreground preemption unavailable"));
    }
    if __cpuid(0x80000000).eax < 0x80000001 || __cpuid(0x80000001).edx & (1 << 20) == 0 {
        return Err(String::from("run: executable data protection unavailable"));
    }
    let root = paging_setup::current_user_pml4().ok_or("run: user address space unavailable")?;
    let time = super::monotonic_ms();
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
    let pid = startup.pid;
    let console = Console::new(program, pid, startup.uid, startup.gid);
    let _startup = StartupGuard;
    // SAFETY: the foreground execution gate serializes entry on the BSP.
    // NXE is enabled before setting any NX leaf. The guard handles early
    // errors, normal exit, timeout, and the fault-kill trampoline.
    let guard = unsafe {
        let saved = Root {
            efer: msr::read(EFER),
            fs: msr::read(FS_BASE),
            gs: msr::read(GS_BASE),
        };
        msr::write(EFER, saved.efer | NXE);
        msr::write(FS_BASE, 0);
        msr::write(GS_BASE, 0);
        saved
    };
    if !paging_setup::enter_user_address_space() || cpu::read_cr3() != root {
        return Err(String::from("run: cannot enter user address space"));
    }
    RING3_EXEC.store(true, Ordering::Relaxed);
    scheduler::begin_root(root, program.entry(), stack.pointer(), startup);
    if !scheduler::owns_context(root) {
        return Err(String::from("run: cannot reserve private process"));
    }
    PageTableMapper::new(root)
        .hide_user_pages(
            &mut CloneFrames::new(),
            Virt(orbita_abi::APP_BASE),
            orbita_abi::APP_END - orbita_abi::APP_BASE,
        )
        .ok_or("run: cannot isolate application memory")?;
    for r in program.regions() {
        map(
            root,
            r.address(),
            r.length(),
            0,
            r.data(),
            r.rights().into(),
        )?;
    }
    if !program.imports().is_empty() {
        map(root, native::GATES, native::PAGE, 0, &program.gates(), 5)?;
    }
    map(
        root,
        STACK_BASE,
        STACK_SIZE,
        stack.pointer() - STACK_BASE,
        stack.data(),
        3,
    )?;
    let mut frame = ResumeFrame::zeroed();
    frame.cr3 = root;
    frame.rip = program.entry();
    frame.rsp = stack.pointer();
    frame.rflags = 0x202;
    frame.fpu = context::Registers::default().fpu;
    let start = super::monotonic_ms();
    *PROCESS.lock() = Some(Process {
        root,
        platform: program.platform(),
        console,
        memory: Memory(program.address_space()),
        calls: 0,
        deadline: start.saturating_add(FOREGROUND_MS),
        exit: None,
    });
    ACTIVE.store(true, Ordering::Relaxed);
    // A full switch also flushes the TLB after the final NX changes and
    // clears all general and floating point registers before user entry.
    syscall::request_switch(&frame);
    // SAFETY: all code, import and data pages have their final protections.
    // Linux and Win64 each receive their required stack alignment. Only the
    // pending frame is restored, and the only return paths stop this root.
    let result = unsafe { syscall::enter_ring3(frame.rip, frame.rsp) };
    ACTIVE.store(false, Ordering::Relaxed);
    let process = PROCESS.lock().take().expect("console return");
    let end = super::monotonic_ms();
    drop(guard);
    let status = if result == syscall::FAULT_KILL_SENTINEL {
        139
    } else {
        process.exit.ok_or("run: process did not exit")?
    };
    orbita_platform::log_line_fmt(format_args!(
        "native: {:?} ring3 pid={pid} calls={} exit={status} load_ms={} run_ms={}",
        process.platform,
        process.calls,
        start.saturating_sub(time),
        end.saturating_sub(start),
    ));
    let (stdout, stderr) = process.console.into_streams();
    if !stderr.is_empty() {
        // Keep diagnostics out of redirected standard output.
        orbita_platform::log_line_fmt(format_args!(
            "native stderr: {}",
            String::from_utf8_lossy(&stderr)
        ));
    }
    Ok((status, String::from_utf8_lossy(&stdout).into_owned()))
}
