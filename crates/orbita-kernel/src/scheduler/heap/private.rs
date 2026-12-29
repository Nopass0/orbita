//! One stopped desktop thread. IRQ delivery stays masked across changing
//! the user's PTE, releasing its old reference and invalidating that leaf.
use super::*;

// Keep diagnostic counters out of the default kernel. The hot path never
// allocates or prints. Report once per family on final teardown. Counts
// include successful ranges rolled back after a subsequent fork failure.
#[cfg(any(feature = "test-private-fork", feature = "test-fork-profile"))]
#[derive(Default)]
pub(super) struct Stats {
    pub(super) pages: u64,
    user_copy: u64,
    user_promote: u64,
    kernel_copy: u64,
    kernel_promote: u64,
}

#[cfg(feature = "test-private-fork")]
impl Stats {
    pub(super) fn report(&self) {
        if self.pages != 0 {
            orbita_platform::log_line_fmt(format_args!(
                "private fork: pages={} user_copy={} user_promote={} kernel_copy={} kernel_promote={}",
                self.pages,
                self.user_copy,
                self.user_promote,
                self.kernel_copy,
                self.kernel_promote
            ));
        }
    }
}

fn family(sched: &mut Scheduler, root: u64) -> Option<&mut PrivateHeap> {
    if suspended()
        || root == 0
        || root != read_cr3()
        || sched.root != root
        || sched.cow.is_some()
        || sched.current != sched.leader
        || sched.states.len() != 1
    {
        return None;
    }
    let heap = &mut sched.states.first_mut()?.heap;
    if heap.root != root || heap.shared().is_some() {
        return None;
    }
    Some(heap)
}

/// Read only this stopped family's cumulative counters. Keep the scheduler
/// lock out of formatting and serial output. Failed lookups have no sample.
#[cfg(feature = "test-fork-profile")]
pub(crate) fn fork_activity() -> Option<[u64; 5]> {
    let mut guard = SCHEDULER.try_lock()?;
    let stats = &family(guard.as_mut()?, read_cr3())?.fork_stats;
    Some([
        stats.pages, stats.user_copy, stats.user_promote, stats.kernel_copy, stats.kernel_promote,
    ])
}

fn resolve(heap: &mut PrivateHeap, root: u64, address: u64, error: u64) -> Option<bool> {
    let mut aliases = heap.aliases.try_lock()?;
    let mut fresh = None;
    let result = aliases.resolve_write(
        &mut CloneFrames::new(),
        root,
        address,
        error,
        orbita_mm::persistent_frame_owned,
        || {
            // This frame was budgeted at fork and remains reserved even
            // while another process family is active.
            fresh = Some(orbita_mm::allocate_persistent_frame()?.start.0);
            fresh
        },
    );
    if result.is_none() {
        if let Some(p) = fresh {
            free_frame(p);
        }
        return None;
    }
    // SAFETY: the exact current page in a frozen, non-global private
    // address space. The experiment is excluded from paired user execution.
    unsafe { core::arch::asm!("invlpg [{}]",in(reg) address,options(nostack,preserves_flags)) };
    result
}

pub(in crate::scheduler) fn private_fault(root: u64, address: u64, error: u64) -> Option<()> {
    let mut guard = SCHEDULER.try_lock()?;
    let sched = guard.as_mut()?;
    let heap = family(sched, root)?;
    let _copied = resolve(heap, root, address, error)?;
    #[cfg(any(feature = "test-private-fork", feature = "test-fork-profile"))]
    if _copied {
        heap.fork_stats.user_copy += 1;
    } else {
        heap.fork_stats.user_promote += 1;
    }
    Some(())
}

pub(crate) fn prepare_private_output(root: u64, at: u64, len: u64) -> Option<()> {
    let mut guard = SCHEDULER.try_lock()?;
    let sched = guard.as_mut()?;
    let heap = family(sched, root)?;
    let end = at.checked_add(len)?;
    if at < sparse::BASE || end > sparse::END || !(1..=sparse::LIMIT).contains(&len) {
        return None;
    }
    let mut ptr = at & !((PAGE_SIZE as u64) - 1);
    let mem = CloneFrames::new();
    // No kernel writes through the user VA until the caller validates
    // every chunk. Never depend on #PF retry or supervisor CR0.WP.
    while ptr < end {
        if !sparse::writable(&mem, root, ptr, 1) {
            let _copied = resolve(heap, root, ptr, 7)?;
            #[cfg(any(feature = "test-private-fork", feature = "test-fork-profile"))]
            if _copied {
                heap.fork_stats.kernel_copy += 1;
            } else {
                heap.fork_stats.kernel_promote += 1;
            }
        }
        ptr += PAGE_SIZE as u64;
    }
    sparse::writable(&mem, root, at, len).then_some(())
}
