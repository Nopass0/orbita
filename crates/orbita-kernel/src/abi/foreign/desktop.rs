//! Linux desktop traps on the BSP. Unlike a same-process SDK context, the
//! return destination is a trusted Rust frame on the kernel stack. A CPU
//! fault or invalid register image can only stop this job.
use super::{
    CloneFrames, EFER, FS_BASE, GS_BASE, NXE, RING3_EXEC, cpu, msr, random, scheduler, syscall,
};
use crate::abi::{context, os_info_snapshot};
use core::{
    arch::x86_64::__cpuid,
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use orbita_abi::{SyscallReq, context as abi, nr};
use orbita_arch_x86_64::{ap_user::timestamp, smp_ap};
use orbita_linux_abi::kernel::{self, LocalCalls, Notices, Services, Sound, Stop};
use orbita_mm::paging::{PageTableMapper, Virt, fixed, sparse};
use spin::Once;

#[cfg(feature = "desktop-usb-files")]
mod file_blocks;

#[cfg(feature = "parallel-quantum")]
pub(in crate::abi) mod pair;

#[cfg(any(feature = "test-demand-primary", feature = "command-pages"))]
mod primary;
#[cfg(feature = "test-owner-profile")]
pub(in crate::abi) use primary::OwnerTiming;

// Sample the actual stopped-owner gate at presentation and independently
// check its identity with CPUID outside the entry loop.
#[cfg(any(feature = "test-page-gdtr", feature = "test-source-owner-gdtr"))]
pub(in crate::abi) fn gdtr_matches_bsp_owner() -> bool {
    primary::stack_owner() && smp_ap::apic_id() == BSP.load(Ordering::Acquire)
}

#[cfg(feature = "desktop-breakpoint")]
const BREAKPOINT_STOP: u64 = 3;

static OWNER: AtomicU64 = AtomicU64::new(0);
// Only set after Slice::start has checked ownership and hidden the SDK window.
// Never used to enable disk access or the Telegram delivery channel.
#[cfg(feature = "command-pages")]
static COMMAND_OWNER: AtomicU64 = AtomicU64::new(0);
static BSP: AtomicU32 = AtomicU32::new(u32::MAX);
static RUNNING: AtomicBool = AtomicBool::new(false);
// True only while the BSP owns a fixed primary foreground command.
// Neither desktop jobs nor ordinary relocatable programs inherit this.
static FIXED: AtomicBool = AtomicBool::new(false);
static REASON: AtomicU64 = AtomicU64::new(0);
// Only set while one verified user entry is in flight on the BSP.
// The mutex is never held across a transition into user mode.
#[cfg(not(feature = "desktop-local-profile"))]
static LOCAL: spin::Mutex<Option<(LocalCalls, u64)>> = spin::Mutex::new(None);
#[cfg(feature = "desktop-local-profile")]
pub(in crate::abi) mod local_profile;
#[cfg(feature = "desktop-local-profile")]
static LOCAL: spin::Mutex<local_profile::Slot> = spin::Mutex::new(local_profile::Slot::new());
// Written only by the BSP for one in-flight frame. The AP reports its
// own interval. A kill without a resumable frame ends at the trampoline.
static STOP_TICK: AtomicU64 = AtomicU64::new(0);
static EPOCH: Once<(u64, u64)> = Once::new();

// Convert one calibrated sample. The fractional part must survive both
// the short reply and a scheduler stop. RTC supplies the initial epoch only.
fn monotonic_ns() -> u64 {
    (crate::gui::now_s() * 1_000_000_000.) as u64
}

/// Reuse the same RTC anchor in the Windows and desktop Linux ABIs.
/// None leaves the caller free to consult the RTC before desktop setup.
pub(crate) fn wall_ns() -> Option<u64> {
    let &(epoch, at) = EPOCH.get()?;
    Some(epoch.saturating_add(monotonic_ns().saturating_sub(at)))
}

// Only the BSP services desktop traps. Bound the total to a single turn so
// a foreground command or another window cannot contribute to this launch.
#[cfg(feature = "test-kit")]
static REPLY_US: AtomicU64 = AtomicU64::new(u64::MAX);

#[cfg(feature = "test-kit")]
pub(in crate::abi) fn now_us() -> u64 {
    (crate::gui::now_s() * 1_000_000.) as u64
}

#[cfg(feature = "test-kit")]
pub(in crate::abi) fn measure_replies<T>(run: impl FnOnce() -> T) -> (T, u64) {
    REPLY_US.store(0, Ordering::Relaxed);
    let value = run();
    (value, REPLY_US.swap(u64::MAX, Ordering::Relaxed))
}

#[cfg(any(feature = "command-stack", feature = "command-root", any(feature = "test-source-desktop-disk", feature = "desktop-usb-files")))]
pub(super) fn stack_bsp() -> bool {
    let bsp = BSP.load(Ordering::Acquire);
    bsp != u32::MAX && smp_ap::apic_id() == bsp && !RUNNING.load(Ordering::Relaxed)
}

#[cfg(feature = "command-stack")]
extern "win64" fn page_stop(address: u64, error: u64) -> bool {
    #[cfg(any(feature = "test-demand-primary", feature = "command-pages"))]
    if RUNNING.load(Ordering::Relaxed) {
        return primary::capture(address, error);
    }
    stack_bsp() && super::v2_stack::capture(address, error)
}

// Called by the CPL3 interrupt gate with IF masked. No locks, memory
// service, user pointers, device access or scheduling on the TSS stack.
#[cfg(feature = "desktop-breakpoint")]
extern "win64" fn breakpoint_stop() -> bool {
    #[cfg(feature = "parallel-quantum")]
    if pair::active() {
        return false;
    }
    let root = OWNER.load(Ordering::Relaxed);
    if root == 0 || !RUNNING.load(Ordering::Relaxed)
        || root != cpu::read_cr3() || smp_ap::apic_id() != BSP.load(Ordering::Acquire)
        || !syscall::ring3_active() || syscall::switch_pending()
        || REASON.load(Ordering::Relaxed) != 0
    {
        return false;
    }
    STOP_TICK.store(timestamp(), Ordering::Relaxed);
    REASON.store(BREAKPOINT_STOP, Ordering::Relaxed);
    true
}

pub(in crate::abi) fn install(notices: Notices, sound: Sound, heap_bytes: usize) -> bool {
    if __cpuid(0x80000000).eax < 0x80000001 || __cpuid(0x80000001).edx & (1 << 20) == 0 {
        return false;
    }
    BSP.store(smp_ap::apic_id(), Ordering::Release);
    if let Some(seconds) = crate::gui::unix_time() {
        EPOCH.call_once(|| (seconds.saturating_mul(1_000_000_000), monotonic_ns()));
    }
    // SAFETY: installed on the BSP before desktop entry. The handler
    // accepts only this gate's direct stopped-frame protocol.
    #[cfg(all(not(feature = "command-stack"), any(feature = "test-demand-primary", feature = "command-pages")))]
    unsafe { cpu::install_page_stop(primary::capture) };
    #[cfg(feature = "command-stack")]
    unsafe { cpu::install_page_stop(page_stop) };
    // SAFETY: one BSP registration before user entry. The callback
    // checks the running owner and records a stop only for that root.
    #[cfg(feature = "desktop-breakpoint")]
    unsafe { orbita_arch_x86_64::breakpoint::install(breakpoint_stop) };
    kernel::install(Services {
        enter,
        #[cfg(any(feature = "test-demand-primary", feature = "command-pages"))]
        enter_primary: primary::enter,
        #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
        desktop_disk_owner: library_root,
        #[cfg(feature = "stack-pages")]
        stack_owner: primary::stack_owner,
        #[cfg(feature = "parallel-quantum")]
        pair_available: pair::available,
        #[cfg(feature = "parallel-quantum")]
        enter_pair: pair::enter_pair,
        #[cfg(feature = "parallel-quantum")]
        enter_on: pair::enter_on,
        pages,
        commit_image,
        map_program,
        read,
        read_parked,
        write,
        clear,
        now_ns: monotonic_ns,
        wall_ns,
        random,
        memory_info: os_info_snapshot,
        heap_bytes,
        free_heap: || crate::ALLOCATOR.stats().free_bytes,
        #[cfg(feature = "desktop-usb-files")]
        file_block: || library_root().map(|_| file_blocks::allocate as kernel::AllocateBlock),
        #[cfg(not(feature = "desktop-usb-files"))]
        file_block: || None,
        sound: Some(sound),
        notices: Some(notices),
    })
}

/// The scheduler has just switched to this job's private root. No process
/// references or TLS pointers are allowed to escape a slice.
pub(in crate::abi) struct Slice {
    efer: u64,
    fs: u64,
    gs: u64,
}

impl Slice {
    pub(super) fn command(root: u64, fixed_image: bool) -> Option<Self> {
        let slice = Self::start(root, true)?;
        FIXED.store(fixed_image, Ordering::Relaxed);
        #[cfg(feature = "command-pages")]
        if !fixed_image {
            COMMAND_OWNER.store(root, Ordering::Release);
        }
        Some(slice)
    }

    pub(in crate::abi) fn start(root: u64, fresh: bool) -> Option<Self> {
        if root == 0
            || !RING3_EXEC.load(Ordering::Relaxed)
            || cpu::read_cr3() != root
            || smp_ap::apic_id() != BSP.load(Ordering::Acquire)
            || !scheduler::owns_context(root)
            || syscall::switch_pending()
            || OWNER
                .compare_exchange(0, root, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            return None;
        }
        // SAFETY: BSP exclusive, user interrupts masked. This guard restores
        // all three bases on success, scheduler yield and process death.
        let saved = unsafe {
            let saved = Self {
                efer: msr::read(EFER),
                fs: msr::read(FS_BASE),
                gs: msr::read(GS_BASE),
            };
            msr::write(EFER, saved.efer | NXE);
            msr::write(FS_BASE, 0);
            msr::write(GS_BASE, 0);
            saved
        };
        // A validated direct root has never exposed SDK data pages.
        // Synchronous commands still need to hide their inherited window.
        if fresh && !scheduler::direct_context(root) {
            PageTableMapper::new(root).hide_user_pages(
                &mut CloneFrames::new(),
                Virt(orbita_abi::APP_BASE),
                orbita_abi::APP_END - orbita_abi::APP_BASE,
            )?;
            // SAFETY: reload the same stopped root after removing user access.
            unsafe { crate::paging_setup::switch_cr3(root) };
        }
        Some(saved)
    }
}

impl Drop for Slice {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Relaxed);
        FIXED.store(false, Ordering::Relaxed);
        #[cfg(feature = "command-pages")]
        COMMAND_OWNER.store(0, Ordering::Release);
        OWNER.store(0, Ordering::Release);
        // SAFETY: no code from the private user windows runs outside a
        // slice. The next slice restores NXE before accessing any leaf.
        unsafe {
            msr::write(FS_BASE, self.fs);
            msr::write(GS_BASE, self.gs);
            msr::write(EFER, self.efer);
        }
    }
}

// Fault recovery is voluntary only for this BSP's direct user entry.
// Neither a sibling processor nor a kernel copyout may enter this path.
#[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
pub(crate) fn private_fault_owner(root: u64) -> bool {
    root != 0 && RUNNING.load(Ordering::Relaxed)
        && OWNER.load(Ordering::Relaxed) == root
        && smp_ap::apic_id() == BSP.load(Ordering::Acquire)
}

fn stopped() -> Option<u64> {
    // The BSP can already be back in kernel mode while the peer is still
    // using this root. Keep guest memory and all mappings frozen until join.
    #[cfg(feature = "parallel-quantum")]
    if pair::active() {
        return None;
    }
    let owner = OWNER.load(Ordering::Relaxed);
    (owner != 0 && !RUNNING.load(Ordering::Relaxed) && owner == cpu::read_cr3()).then_some(owner)
}

/// Only the stopped BSP can access an immutable package on behalf of
/// the original, validated direct desktop family. Never read from a trap.
#[cfg(any(feature = "test-demand-libraries", any(feature = "test-source-desktop-disk", feature = "desktop-usb-files")))]
pub(in crate::abi) fn library_root() -> Option<u64> {
    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    if syscall::ring3_active() {
        return None;
    }
    let root = stopped()?;
    // BSP registration and Slice::start retain their independent CPUID
    // checks. Only the repeated check on a stopped disk owner uses GDTR.
    #[cfg(all(feature = "desktop-media-gdtr", any(feature = "test-source-desktop-disk", feature = "desktop-usb-files")))]
    let cpu = orbita_arch_x86_64::gdt::current_bsp_apic()?;
    #[cfg(not(all(feature = "desktop-media-gdtr", any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))))]
    let cpu = smp_ap::apic_id();
    (cpu == BSP.load(Ordering::Acquire)
        && !FIXED.load(Ordering::Relaxed)
        && !syscall::switch_pending()
        && scheduler::direct_context(root)
        && scheduler::owns_context(root)).then_some(root)
}

/// Acquire verified storage only on the BSP between guest entries.
#[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
pub(in crate::abi) fn pin_primary(image: orbita_linux_abi::profile::PinnedRx) -> bool {
    smp_ap::apic_id() == BSP.load(Ordering::Acquire)
        && !FIXED.load(Ordering::Relaxed)
        && stopped().is_some_and(|root| scheduler::pin_primary(root, image).is_some())
}

/// Finish the initial installation and return the mapped byte count.
#[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
pub(in crate::abi) fn seal_primary() -> Option<u64> {
    (smp_ap::apic_id() == BSP.load(Ordering::Acquire)).then_some(())?;
    scheduler::seal_primary(stopped()?)
}

/// Only the BSP services sockets, between timer stops. Never let a user
/// address, a stack borrow or a network callback cross the next entry.
pub(in crate::abi) fn network<T>(
    op: impl FnOnce(&mut orbita_net::NetworkStack) -> Result<T, i32>,
) -> Result<T, i32> {
    if stopped().is_none() || smp_ap::apic_id() != BSP.load(Ordering::Acquire) {
        return Err(13);
    }
    op(crate::abi::net_stack().ok_or(101)?)
}

fn pages(op: u64, at: u64, len: u64, arg: u64) -> bool {
    stopped().is_some()
        && scheduler::isolated_pages(
            SyscallReq {
                nr: nr::USER_PAGES,
                a1: op,
                a2: at,
                a3: len,
                a4: arg,
                ret: 0,
            },
            FIXED.load(Ordering::Relaxed),
        )
        .is_some()
}

// The loader borrows kernel bytes only while this private root is stopped.
// Fixed command overlays keep using the ordinary page operations.
fn commit_image(at: u64, len: u64, prot: u32, bytes: &[u8]) -> bool {
    stopped().is_some()
        && at >= sparse::BASE
        && (1..=sparse::LIMIT).contains(&len)
        && at.checked_add(len).is_some_and(|end| end <= sparse::END)
        && bytes.len() as u64 <= len
        && scheduler::commit_image(at, len, prot, bytes).is_some()
}

fn map_program(mapping: kernel::ProgramMapping, len: u64, prot: u32) -> bool {
    // Only direct desktop roots have a private write fault handler.
    // Console roots keep the ordinary copy with its own budget checks.
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
    if let kernel::ProgramMapping::PrivateFork { slot, at } = &mapping
        && stopped().is_some_and(|root| !scheduler::direct_context(root))
    {
        return matches!(prot, 2 | 3)
            && smp_ap::apic_id() == BSP.load(Ordering::Acquire)
            && pages(abi::COPY_RANGE, *at, len, u64::from(*slot));
    }
    stopped().is_some()
        && smp_ap::apic_id() == BSP.load(Ordering::Acquire)
        && scheduler::map_program(mapping, len, prot).is_some()
}

/// Check the entire address range before changing even its first byte.
/// A large program segment can span many bounded page operations.
fn permits(at: u64, len: usize, writable: bool) -> bool {
    let Some(root) = stopped() else { return false };
    let Some(end) = at.checked_add(len as u64).filter(|n| *n <= sparse::END) else {
        return false;
    };
    let fixed = FIXED.load(Ordering::Relaxed) && at >= fixed::BASE && end <= fixed::END;
    if len == 0 || (at < sparse::BASE && !fixed) {
        return false;
    }
    let mem = CloneFrames::new();
    let mut start = at;
    while start < end {
        let n = (end - start).min(sparse::LIMIT);
        let ok = if fixed {
            fixed::permits(&mem, root, start, n, writable)
        } else if writable {
            prepare_write(&mem, root, start, n)
        } else {
            sparse::readable(&mem, root, start, n)
        };
        if !ok {
            return false;
        }
        start += n;
    }
    true
}

fn prepare_write(mem: &CloneFrames, root: u64, at: u64, len: u64) -> bool {
    if sparse::writable(mem, root, at, len) {
        return true;
    }
    #[cfg(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
    if smp_ap::apic_id() == BSP.load(Ordering::Acquire) {
        return scheduler::prepare_private_output(root, at, len).is_some();
    }
    false
}

fn read(at: u64, dst: &mut [u8]) -> bool {
    if !permits(at, dst.len(), false) {
        return false;
    }
    // SAFETY: the stopped private root owns all checked source pages. The
    // kernel destination cannot alias a user frame. No reference is kept.
    unsafe { ptr::copy_nonoverlapping(at as *const u8, dst.as_mut_ptr(), dst.len()) };
    true
}

fn read_parked(slot: u32, at: u64, dst: &mut [u8]) -> bool {
    smp_ap::apic_id() == BSP.load(Ordering::Acquire) && stopped().is_some_and(|root| {
        scheduler::read_parked(root, slot, at, dst).is_some()
    })
}

fn write(at: u64, src: &[u8]) -> bool {
    if !permits(at, src.len(), true) {
        return false;
    }
    // SAFETY: destination is writable and disjoint from the kernel buffer.
    unsafe { ptr::copy_nonoverlapping(src.as_ptr(), at as *mut u8, src.len()) };
    true
}

fn clear(at: u64, len: usize) -> bool {
    if !permits(at, len, true) {
        return false;
    }
    // SAFETY: the complete range is writable in this stopped root.
    unsafe { ptr::write_bytes(at as *mut u8, 0, len) };
    true
}

/// Answer only nonblocking local requests for the current thread. A
/// refusal is always handed to the normal Linux handler, never the SDK.
pub(super) fn syscall(number: u64) -> bool {
    if !RUNNING.load(Ordering::Relaxed) {
        return false;
    }
    let trap = timestamp();
    if LocalCalls::accepts(number) {
        #[cfg(feature = "test-kit")]
        let total = REPLY_US.load(Ordering::Relaxed);
        #[cfg(feature = "test-kit")]
        let started = (total != u64::MAX).then(now_us);
        if local_reply(number, trap).is_some() {
            #[cfg(feature = "test-kit")]
            if let Some(started) = started {
                let elapsed = now_us().saturating_sub(started);
                REPLY_US.store(total.saturating_add(elapsed), Ordering::Relaxed);
            }
            return true;
        }
    }
    finish_stop(abi::SYSCALL, trap)
}

fn local_reply(number: u64, trap: u64) -> Option<()> {
    let mut slot = LOCAL.lock();
    #[cfg(not(feature = "desktop-local-profile"))]
    let (calls, ticks) = slot.as_mut()?;
    #[cfg(feature = "desktop-local-profile")]
    let (calls, ticks) = slot.batch.as_mut()?;
    // One authorization and one bounded reply for either return path.
    // No user or trap-image reference escapes across the callback.
    let mut answer = |rax: u64, root: u64, rip: u64, rsp: u64, args: [u64; 3]| {
        let mem = CloneFrames::new();
        if rax != number
            || root == 0
            || root != OWNER.load(Ordering::Relaxed)
            || root != cpu::read_cr3()
            || syscall::switch_pending()
            || !(sparse::BASE..=sparse::END).contains(&rsp)
            || !sparse::executable(&mem, root, rip)
        {
            return None;
        }
        calls.reply(number, args, monotonic_ns, |at, bytes| {
            if !sparse::writable(&mem, root, at, bytes.len() as u64) {
                return false;
            }
            // SAFETY: the complete range belongs to this stopped thread
            // and is writable. A private COW page must take the slow path.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len()) };
            true
        })
    };
    #[cfg(feature = "desktop-local-frame")]
    // SAFETY: BSP SYSCALL alone calls this handler, with IF masked. AP
    // requests do not occupy the active capture. The callback only checks
    // mappings, reads clocks, and writes checked bytes. It cannot schedule,
    // install a switch or enter a child on this stack.
    let in_place = match unsafe {
        syscall::reply_on_capture(|r| answer(r.rax, r.cr3, r.rip, r.rsp, r.args))
    } {
        syscall::LocalReturn::Published => true,
        syscall::LocalReturn::Unavailable => false,
        syscall::LocalReturn::Declined => return None,
    };
    #[cfg(not(feature = "desktop-local-frame"))]
    let in_place = false;
    if !in_place {
        let mut frame = syscall::captured_frame();
        frame.rax = answer(
            frame.rax, frame.cr3, frame.rip, frame.rsp, [frame.rdi, frame.rsi, frame.rdx],
        )?;
        frame.rflags = (frame.rflags & 0xcd5) | 0x202;
        let mxcsr = u32::from_le_bytes(frame.fpu[24..28].try_into().unwrap()) & 0xffbf;
        frame.fpu[24..28].copy_from_slice(&mxcsr.to_le_bytes());
        // SAFETY: same thread, trusted root, checked executable return PC
        // and stack. Neither TLS nor mappings changed. IF stays set.
        unsafe { syscall::request_context_switch(&frame) };
    }
    let end = timestamp();
    *ticks = ticks.saturating_add(end.saturating_sub(trap));
    #[cfg(feature = "desktop-local-profile")]
    slot.reply(OWNER.load(Ordering::Relaxed), number, in_place, trap, end);
    Some(())
}

/// Consume the trap unconditionally once user execution has started. Even
/// malformed requests cannot reach an SDK handler or a different process.
pub(super) fn stop(reason: u64) -> bool {
    if !RUNNING.load(Ordering::Relaxed) {
        return false;
    }
    finish_stop(reason, timestamp())
}

fn finish_stop(reason: u64, trap: u64) -> bool {
    STOP_TICK.store(trap, Ordering::Relaxed);
    REASON.store(reason, Ordering::Relaxed);
    syscall::finish_ring3(0);
    true
}

fn enter(
    regs: &mut abi::Registers,
    labels: Option<abi::linux::Linux>,
) -> Option<kernel::Entry> {
    let root = stopped()?;
    validated(root, regs).then_some(())?;
    run_validated(root, regs, labels)
}

fn validated(root: u64, regs: &mut abi::Registers) -> bool {
    let mem = CloneFrames::new();
    !syscall::switch_pending()
        && regs.sanitize()
        && (sparse::executable(&mem, root, regs.rip)
            || (FIXED.load(Ordering::Relaxed) && fixed::executable(&mem, root, regs.rip)))
        && (sparse::BASE..=sparse::END).contains(&regs.rsp)
}

// The caller checked the root and frame before releasing a second CPU.
// This path never opens the memory service gate while a peer is running.
fn run_validated(
    root: u64,
    regs: &mut abi::Registers,
    labels: Option<abi::linux::Linux>,
) -> Option<kernel::Entry> {
    let (reason, completed, cpu) = run_frame(root, regs, labels)?;
    stopped_reason(reason).map(|stop| (stop, completed, cpu))
}

fn stopped_reason(reason: u64) -> Option<Stop> {
    match reason {
        abi::SYSCALL => Some(Stop::Syscall),
        abi::TIMER => Some(Stop::Timer),
        #[cfg(feature = "desktop-breakpoint")]
        BREAKPOINT_STOP => Some(Stop::Breakpoint),
        syscall::FAULT_KILL_SENTINEL => Some(Stop::UserFault),
        _ => None,
    }
}

fn run_frame(
    root: u64,
    regs: &mut abi::Registers,
    labels: Option<abi::linux::Linux>,
) -> Option<(u64, kernel::LocalReplies, kernel::CpuTime)> {
    let frame = context::frame_for(root, regs);
    let batch = labels.map(|labels| (LocalCalls::new(labels), 0));
    #[cfg(not(feature = "desktop-local-profile"))]
    { *LOCAL.lock() = batch; }
    #[cfg(feature = "desktop-local-profile")]
    { LOCAL.lock().batch = batch; }
    // Scope the existing redacted CPU observer to this single verified
    // desktop entry. A stopped BSP with no peer owns this exact CR3.
    #[cfg(feature = "desktop-usb-outcome")]
    let watch = (library_root() == Some(root)).then(|| {
        // SAFETY: library_root excludes nested entries and active peers.
        // Linux threads have no fixed shared stack. The empty interval
        // suppresses all stack-relative claims (only low/other survive).
        unsafe { orbita_arch_x86_64::private_fault::Watch::begin(root, 0, 0) }
    });
    STOP_TICK.store(0, Ordering::Relaxed);
    REASON.store(0, Ordering::Relaxed);
    RUNNING.store(true, Ordering::Relaxed);
    // SAFETY: sanitized registers, verified executable leaf, kernel-selected
    // selectors and CR3. All preceding page edits completed invalidation.
    // The IRQ and syscall handlers always unwind this exact trampoline.
    let (code, start, end) = unsafe {
        msr::write(FS_BASE, regs.fs_base);
        syscall::request_context_switch(&frame);
        let start = timestamp();
        let code = syscall::enter_ring3(frame.rip, frame.rsp);
        (code, start, timestamp())
    };
    RUNNING.store(false, Ordering::Relaxed);
    // SAFETY: interrupts are masked again. Restore the per-slice base
    // even on faults before performing any other desktop work.
    let fs = unsafe {
        let fs = msr::read(FS_BASE);
        msr::write(FS_BASE, 0);
        fs
    };
    #[cfg(feature = "desktop-usb-outcome")]
    let observation = watch.map(|w| w.finish());
    #[cfg(not(feature = "desktop-local-profile"))]
    let (completed, local) = LOCAL.lock().take()
        .map_or((kernel::LocalReplies::default(), 0), |(batch, ticks)| (batch.snapshot(), ticks));
    let stop = STOP_TICK.load(Ordering::Relaxed);
    #[cfg(feature = "desktop-local-profile")]
    let (completed, local) = LOCAL.lock().stopped(root, start, stop, end);
    let time = kernel::CpuTime::from_ticks(
        start,
        stop,
        end,
        local,
        crate::gui::tsc_ns,
    );
    if cpu::read_cr3() != root {
        return None;
    }
    if code == syscall::FAULT_KILL_SENTINEL {
        // The kill trampoline did not capture a resumable register image.
        // Only an unambiguous user kill on the same stopped root may be
        // isolated to a child. A peer still in flight invalidates the pair.
        #[cfg(feature = "desktop-usb-outcome")]
        let completed = match observation {
            Some(class) if library_root() == Some(root) => completed.with_exception(class),
            _ => completed,
        };
        return (stopped() == Some(root)
            && !syscall::switch_pending()
            && REASON.load(Ordering::Relaxed) == 0)
            .then_some((syscall::FAULT_KILL_SENTINEL, completed, time));
    }
    let captured = syscall::captured_frame();
    if captured.cr3 != root || captured.rip >= 1 << 47 || captured.rsp >= 1 << 47 {
        return None;
    }
    #[cfg(feature = "desktop-breakpoint")]
    if REASON.load(Ordering::Relaxed) == BREAKPOINT_STOP
        && (code != 0 || captured.code32 != 0 || stopped() != Some(root) || syscall::switch_pending())
    {
        return None;
    }
    *regs = context::registers(captured, fs);
    Some((REASON.load(Ordering::Relaxed), completed, time))
}
