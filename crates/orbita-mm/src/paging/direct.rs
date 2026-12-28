//! Build all private tables of an inactive direct root in one allocation.
use super::{
    ADDR_MASK, ENTRIES, FrameMemory, HUGE, PAGE_SIZE, PAGE_SIZE_2M, PRESENT, USER, UserSpaceLayout,
    WRITABLE, alloc::vec::Vec, fixed, inherited_root,
};
use crate::{PERSISTENT_FRAMES, PageFrame, PersistentFrameAllocator, PhysAddr};
use core::mem::MaybeUninit;
use spin::Mutex;

#[cfg(test)]
mod tests;

const LINK: u64 = PRESENT | WRITABLE | USER;

pub(super) fn table_count(layout: UserSpaceLayout) -> Option<usize> {
    if !layout.is_valid()
        || layout.base == 0
        || !layout.size.is_multiple_of(PAGE_SIZE_2M)
        || layout.base.checked_add(layout.size)? > 1 << 30
    {
        return None;
    }
    Some(3 + (layout.size / PAGE_SIZE_2M) as usize)
}

/// Build the same supervisor-only SDK window as [`super::map_direct_user_space`]
/// using a single batch from the persistent pool. The caller supplies a
/// stopped source root, the firmware-reserved layout and an empty ownership
/// list. On success the list owns the PML4, PDPT, PD and PTs in that order.
/// On failure no frames are transferred. No SDK data pages are allocated.
pub fn map_direct_persistent(
    memory: &dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    tables: &mut Vec<u64>,
) -> Option<u64> {
    map_direct_with(&PERSISTENT_FRAMES, memory, source, layout, tables)
}

fn map_direct_with(
    frames: &Mutex<Option<PersistentFrameAllocator>>,
    memory: &dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    tables: &mut Vec<u64>,
) -> Option<u64> {
    let count = table_count(layout)?;
    if !tables.is_empty() || source == 0 || source & !ADDR_MASK != 0 {
        return None;
    }
    // No calls into FrameMemory or the heap while holding the pool lock.
    let child = |entry: u64, parent: u64| {
        let address = entry & ADDR_MASK;
        (entry & (LINK | HUGE) == LINK && address != 0 && address != source && address != parent)
            .then_some(address)
    };
    let root = memory.frame(source)?;
    let pdpt_at = child(root[0], source)?;
    let pdpt = memory.frame(pdpt_at)?;
    let pd_at = child(pdpt[0], pdpt_at)?;
    let pd = memory.frame(pd_at)?;
    tables.try_reserve_exact(count).ok()?;

    let mut guard = frames.lock();
    let pool = guard.as_mut()?;
    tables.resize(count, 0);
    let issued = pool.take_batch(tables);
    let window = layout.base..layout.base + layout.size;
    if issued != count
        || tables.iter().any(|&at| {
            at == 0
                || at & !ADDR_MASK != 0
                || [source, pdpt_at, pd_at].contains(&at)
                || window.contains(&at)
        })
    {
        for &at in &tables[..issued] {
            let released = pool.free_frame(PageFrame {
                start: PhysAddr(at),
            });
            debug_assert!(released);
        }
        tables.clear();
        return None;
    }

    // Every fallible operation is complete. Fill children before parents,
    // replacing inherited APP links in the same pass as the low-PD filter.
    let first = (layout.base / PAGE_SIZE_2M) as usize;
    let pts = &tables[3..];
    // SAFETY: take_batch issued distinct exclusive identity-mapped frames.
    // No source or reserved page is a destination. Each table is completely
    // initialized before the root or any frame can leave the locked pool.
    unsafe {
        for (index, &at) in pts.iter().enumerate() {
            let start = layout.base + index as u64 * PAGE_SIZE_2M;
            fill(at, |i| {
                (start + i as u64 * PAGE_SIZE as u64) | PRESENT | WRITABLE
            });
        }
        fill(tables[2], |i| {
            if (first..first + pts.len()).contains(&i) {
                pts[i - first] | LINK
            } else {
                fixed::inherited(i, pd[i])
            }
        });
        fill(
            tables[1],
            |i| if i == 0 { tables[2] | LINK } else { pdpt[i] },
        );
        fill(tables[0], |i| inherited_root(i, root[i], tables[1]));
    }
    Some(tables[0])
}

// The destination must be one exclusively owned identity-mapped frame.
unsafe fn fill(at: u64, word: impl Fn(usize) -> u64) {
    // SAFETY: the caller guarantees writable storage, not initialized words.
    let table = unsafe { &mut *(at as *mut [MaybeUninit<u64>; ENTRIES]) };
    for (i, dst) in table.iter_mut().enumerate() {
        dst.write(word(i));
    }
}
