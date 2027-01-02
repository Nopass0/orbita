//! Native Android methods. The GUI thread owns one isolated root for a
//! synchronous activity event, including any nested listener calls. It
//! drops all mappings before returning to the desktop.
use super::{CloneFrames, NATIVE_EXECUTIONS, RING3_EXEC, Root, StartupGuard, map};
use crate::{abi::monotonic_ms, paging_setup};
use Error::State as Bad;
use alloc::boxed::Box;
use core::{
    arch::x86_64::__cpuid,
    ptr,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
};
use orbita_abi::context;
use orbita_apk::{
    Error,
    native::{self, Entry, Executor, Image, Slots, Trap},
};
use orbita_arch_x86_64::{
    cpu, smp_ap,
    syscall::{self, ResumeFrame},
    user_timer,
};
use orbita_mm::paging::{PageTableMapper, Virt};
use orbita_process::{native_lifetime::Execution, startup::Startup};
use spin::Mutex;

const TEXT: u64 = context::MAP_BASE;
const DATA: u64 = TEXT + (8 << 20);
const PAGE: u64 = orbita_mm::PAGE_SIZE as u64;
const STACK: u64 = DATA + 3 * PAGE - 16;
const _: () = assert!(size_of::<Slots>() <= PAGE as usize);

// All BSP interrupts are masked outside user mode. An active root owns
// every syscall, including malformed requests and the failure exits.
static BSP: AtomicU32 = AtomicU32::new(u32::MAX);
static ACTIVE: AtomicU64 = AtomicU64::new(0);
static DEADLINE: AtomicU64 = AtomicU64::new(0);
static RESULT: Mutex<Option<Trap>> = Mutex::new(None);

pub(crate) fn install() {
    BSP.store(smp_ap::apic_id(), Ordering::Release);
    native::register(begin);
}

pub(super) fn tick() -> bool {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    if monotonic_ms() >= DEADLINE.load(Ordering::Relaxed) {
        syscall::finish_ring3(124);
    }
    true
}

pub(super) fn dispatch() -> bool {
    let root = ACTIVE.load(Ordering::Relaxed);
    if root == 0 {
        return false;
    }
    let frame = syscall::captured_frame();
    if frame.cr3 == root
        && frame.rsp == STACK
        && frame.rdi == DATA
        && frame.r9 == u64::from(u32::MAX)
        && (TEXT..DATA).contains(&frame.rip)
    {
        *RESULT.lock() = Some(Trap {
            next: frame.rip - TEXT,
            service: frame.rax,
            steps: frame.r8,
        });
    }
    // Never return directly to the instruction following the syscall.
    syscall::finish_ring3(0);
    true
}

struct Event {
    // Drop order matters. Detach the root before releasing its reservation.
    _guard: Root,
    _startup: StartupGuard,
    _execution: Execution<'static>,
    root: u64,
    pid: u32,
    len: usize,
    start: u64,
    calls: u32,
    steps: u32,
}

fn begin(image: &Image) -> Result<Box<dyn Executor>, Error> {
    let time = monotonic_ms();
    if smp_ap::apic_id() != BSP.load(Ordering::Acquire)
        || RING3_EXEC.load(Ordering::Relaxed)
        || !user_timer::available()
        || time == 0
        || syscall::switch_pending()
        || syscall::ring3_active()
        || __cpuid(0x80000000).eax < 0x80000001
        || __cpuid(0x80000001).edx & (1 << 20) == 0
    {
        return Err(Bad);
    }
    let execution = NATIVE_EXECUTIONS.begin().map_err(|_| Bad)?;
    let len = image.code().len();
    if len == 0 || len > 4 << 20 {
        return Err(Error::Limit);
    }
    let root = paging_setup::current_user_pml4().ok_or(Bad)?;
    let startup = Startup::new("activity", [], []).map_err(|_| Bad)?;
    let pid = startup.pid;
    let cleanup = StartupGuard;
    let guard = Root::open(root, TEXT, STACK, startup).map_err(|_| Bad)?;
    PageTableMapper::new(root)
        .hide_user_pages(
            &mut CloneFrames::new(),
            Virt(orbita_abi::APP_BASE),
            orbita_abi::APP_END - orbita_abi::APP_BASE,
        )
        .ok_or(Bad)?;
    // RX text, one RW/NX page of register slots and one RW/NX stack page.
    // The page between the latter two stays unmapped.
    map(
        root,
        TEXT,
        (len as u64).next_multiple_of(PAGE),
        0,
        image.code(),
        5,
    )
    .map_err(|_| Bad)?;
    map(root, DATA, PAGE, 0, &[], 3).map_err(|_| Bad)?;
    map(root, DATA + 2 * PAGE, PAGE, 0, &[], 3).map_err(|_| Bad)?;
    Ok(Box::new(Event {
        _guard: guard,
        _startup: cleanup,
        _execution: execution,
        root,
        pid,
        len,
        start: time,
        calls: 0,
        steps: 0,
    }))
}

impl Executor for Event {
    fn thread_id(&self) -> Option<core::num::NonZeroU64> {
        // owns_context requires the leader to be the sole scheduled thread.
        // The synchronous event owns this root until its guard is dropped.
        if smp_ap::apic_id() != BSP.load(Ordering::Acquire)
            || cpu::read_cr3() != self.root
            || syscall::switch_pending()
            || !crate::scheduler::owns_context(self.root)
            || crate::abi::live_pid() != self.pid
        {
            return None;
        }
        core::num::NonZeroU64::new(self.pid.into())
    }

    fn available_processors(&self) -> Option<core::num::NonZeroU32> {
        core::num::NonZeroU32::new(orbita_arch_x86_64::smp_ap::online_cores())
    }

    fn clock_ns(&self, source: native::Clock) -> Option<u64> {
        match source {
            native::Clock::Unix => super::desktop::wall_ns()
                .or_else(|| crate::gui::unix_time()?.checked_mul(1_000_000_000)),
            // This target has no suspend path. Idle time advances both.
            native::Clock::Elapsed | native::Clock::Awake => crate::gui::android_uptime_ns(),
        }
    }

    fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap, Error> {
        if entry.offset as usize >= self.len
            || entry.steps == 0
            || cpu::read_cr3() != self.root
            || syscall::switch_pending()
        {
            return Err(Bad);
        }
        let mut frame = ResumeFrame::zeroed();
        frame.cr3 = self.root;
        frame.rip = TEXT + u64::from(entry.offset);
        frame.rsp = STACK;
        frame.rdi = DATA;
        frame.r8 = u64::from(entry.steps);
        frame.r9 = u64::from(u32::MAX);
        frame.rflags = 0x202;
        frame.fpu = context::Registers::default().fpu;
        // SAFETY: this root owns a fresh aligned page at DATA, permanently
        // RW until event teardown. Slots consists exclusively of u64 values.
        unsafe { ptr::write(DATA as *mut Slots, *slots) };
        *RESULT.lock() = None;
        DEADLINE.store(monotonic_ms().saturating_add(1000), Ordering::Relaxed);
        ACTIVE.store(self.root, Ordering::Relaxed);
        syscall::request_switch(&frame);
        // SAFETY: the sealed code comes from Image::compile. Its data and
        // stack cannot execute. The only syscall path unwinds to this BSP.
        let result = unsafe { syscall::enter_ring3(frame.rip, frame.rsp) };
        ACTIVE.store(0, Ordering::Relaxed);
        if result == syscall::FAULT_KILL_SENTINEL || cpu::read_cr3() != self.root {
            return Err(Bad);
        }
        let trap = RESULT.lock().take().ok_or(Bad)?;
        if trap.next >= self.len as u64 {
            return Err(Bad);
        }
        // SAFETY: no syscall can change mappings. Image::run checks the
        // return PC and fuel before the activity accepts any slot values.
        *slots = unsafe { ptr::read(DATA as *const Slots) };
        self.calls += 1;
        self.steps += entry.steps.saturating_sub(trap.steps as u32);
        Ok(trap)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        if cfg!(feature = "test-kit") {
            orbita_platform::log_line_fmt(format_args!(
                "native: Android ring3 pid={} code={} calls={} steps={} elapsed_ms={}",
                self.pid,
                self.len,
                self.calls,
                self.steps,
                monotonic_ms().saturating_sub(self.start)
            ));
        }
    }
}
