//! Linux desktop traps on the BSP. Unlike a same-process SDK context, the
//! return destination is a trusted Rust frame on the kernel stack. A CPU
//! fault or invalid register image can only stop this job.
use super::{
    CloneFrames, EFER, FS_BASE, GS_BASE, NXE, RING3_EXEC, cpu, msr, random, scheduler, syscall,
};
use crate::abi::{context, monotonic_ms, os_info_snapshot};
use core::{
    arch::x86_64::__cpuid,
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use orbita_abi::{SyscallReq, context as abi, nr};
use orbita_arch_x86_64::smp_ap;
use orbita_linux_abi::kernel::{self, Notices, Services, Sound, Stop};
use orbita_mm::paging::{PageTableMapper, Virt, fixed, sparse};
use spin::Once;

static OWNER: AtomicU64 = AtomicU64::new(0);
static BSP: AtomicU32 = AtomicU32::new(u32::MAX);
static RUNNING: AtomicBool = AtomicBool::new(false);
// True only while the BSP owns a fixed primary foreground command.
// Neither desktop jobs nor ordinary relocatable programs inherit this.
static FIXED: AtomicBool = AtomicBool::new(false);
static REASON: AtomicU64 = AtomicU64::new(0);
static EPOCH: Once<(u64, u64)> = Once::new();

pub(in crate::abi) fn install(notices: Notices, sound: Sound, heap_bytes: usize) -> bool {
    if __cpuid(0x80000000).eax < 0x80000001 || __cpuid(0x80000001).edx & (1 << 20) == 0 {
        return false;
    }
    BSP.store(smp_ap::apic_id(), Ordering::Release);
    if let Some(seconds) = crate::gui::unix_time() {
        EPOCH.call_once(|| (seconds.saturating_mul(1000), monotonic_ms()));
    }
    kernel::install(Services {
        enter,
        pages,
        read,
        write,
        clear,
        now_ms: monotonic_ms,
        wall_ms: || {
            EPOCH
                .get()
                .map(|(epoch, at)| epoch.saturating_add(monotonic_ms().saturating_sub(*at)))
        },
        random,
        memory_info: os_info_snapshot,
        heap_bytes,
        free_heap: || crate::ALLOCATOR.stats().free_bytes,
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
        if fresh {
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

fn stopped() -> Option<u64> {
    let owner = OWNER.load(Ordering::Relaxed);
    (owner != 0 && !RUNNING.load(Ordering::Relaxed) && owner == cpu::read_cr3()).then_some(owner)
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
            sparse::writable(&mem, root, start, n)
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

fn read(at: u64, dst: &mut [u8]) -> bool {
    if !permits(at, dst.len(), false) {
        return false;
    }
    // SAFETY: the stopped private root owns all checked source pages. The
    // kernel destination cannot alias a user frame. No reference is kept.
    unsafe { ptr::copy_nonoverlapping(at as *const u8, dst.as_mut_ptr(), dst.len()) };
    true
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

/// Consume the trap unconditionally once user execution has started. Even
/// malformed requests cannot reach an SDK handler or a different process.
pub(super) fn stop(reason: u64) -> bool {
    if !RUNNING.load(Ordering::Relaxed) {
        return false;
    }
    REASON.store(reason, Ordering::Relaxed);
    syscall::finish_ring3(0);
    true
}

fn enter(regs: &mut abi::Registers, _: Option<abi::linux::Linux>) -> Option<Stop> {
    let root = stopped()?;
    let mem = CloneFrames::new();
    if syscall::switch_pending()
        || !regs.sanitize()
        || !(sparse::executable(&mem, root, regs.rip)
            || (FIXED.load(Ordering::Relaxed) && fixed::executable(&mem, root, regs.rip)))
        || !(sparse::BASE..=sparse::END).contains(&regs.rsp)
    {
        return None;
    }
    let frame = context::frame_for(root, regs);
    REASON.store(0, Ordering::Relaxed);
    RUNNING.store(true, Ordering::Relaxed);
    // SAFETY: sanitized registers, verified executable leaf, kernel-selected
    // selectors and CR3. All preceding page edits completed invalidation.
    // The IRQ and syscall handlers always unwind this exact trampoline.
    let code = unsafe {
        msr::write(FS_BASE, regs.fs_base);
        syscall::request_context_switch(&frame);
        syscall::enter_ring3(frame.rip, frame.rsp)
    };
    RUNNING.store(false, Ordering::Relaxed);
    // SAFETY: interrupts are masked again. Restore the per-slice base
    // even on faults before performing any other desktop work.
    let fs = unsafe {
        let fs = msr::read(FS_BASE);
        msr::write(FS_BASE, 0);
        fs
    };
    if code == syscall::FAULT_KILL_SENTINEL || cpu::read_cr3() != root {
        return None;
    }
    let captured = syscall::captured_frame();
    if captured.cr3 != root || captured.rip >= 1 << 47 || captured.rsp >= 1 << 47 {
        return None;
    }
    *regs = context::registers(captured, fs);
    match REASON.load(Ordering::Relaxed) {
        abi::SYSCALL => Some(Stop::Syscall),
        abi::TIMER => Some(Stop::Timer),
        _ => None,
    }
}
