//! Build all private tables of an inactive direct root in one allocation.
use super::{
    ADDR_MASK, ENTRIES, FrameMemory, HUGE, PAGE_SIZE, PAGE_SIZE_2M, PRESENT, USER, UserSpaceLayout,
    WRITABLE, alloc::vec::Vec, fixed, inherited_root,
};
use crate::{PERSISTENT_FRAMES, PageFrame, PersistentFrameAllocator, PhysAddr};
use core::mem::MaybeUninit;
use spin::Mutex;

#[cfg(feature = "source-leaves")]
mod leaves;
#[cfg(test)]
mod tests;

const LINK: u64 = PRESENT | WRITABLE | USER;
const ACCESSED: u64 = 1 << 5;
const DIRTY: u64 = 1 << 6;
const SUPERVISOR_2M: u64 = PRESENT | WRITABLE | HUGE;
type Pool = Mutex<Option<PersistentFrameAllocator>>;

/// Private low chain for a program that never runs SDK code. The firmware
/// APP reservation stays identity mapped, supervisor-only, for its lifetime.
/// All three tables are private. No APP data or leaf tables are owned here.
///
/// Keep this owner alive while the root can run. Never pass its address to
/// SDK fork, image replacement or COW teardown. Use [`Self::release`] once
/// all other private mappings have been detached from the inactive root.
#[must_use = "release the private tables after all CPUs have left this root"]
pub struct DirectRoot {
    tables: [u64; Self::TABLE_COUNT],
    layout: UserSpaceLayout,
}

impl DirectRoot {
    /// Physical frame budget for the PML4, first PDPT and first PD.
    pub const TABLE_COUNT: usize = 3;

    /// Build an inactive root for a stopped, kernel-owned source. Supply
    /// only the complete firmware reservation, never a user-selected range.
    /// The kernel's x86-64 identity map already requires 2 MiB leaves.
    /// The new leaves use the same PWT, PCD and PAT index (all zero) as
    /// the 4 KiB direct mapping. The PS bit is not the large-page PAT bit.
    pub fn new(memory: &dyn FrameMemory, source: u64, layout: UserSpaceLayout) -> Option<Self> {
        Self::new_with(&PERSISTENT_FRAMES, memory, source, layout)
    }

    fn new_with(
        frames: &Pool,
        memory: &dyn FrameMemory,
        source: u64,
        layout: UserSpaceLayout,
    ) -> Option<Self> {
        let mut tables = [0; Self::TABLE_COUNT];
        build(frames, memory, source, layout, Tables::Large(&mut tables))?;
        Some(Self { tables, layout })
    }

    /// The supervisor-only reservation validated by [Self::validate].
    pub fn layout(&self) -> UserSpaceLayout {
        self.layout
    }

    /// Physical PML4 address for CR3. Ownership stays with this handle.
    pub fn address(&self) -> u64 {
        self.tables[0]
    }

    /// Check the stopped root without changing any translation. Follow
    /// only owned table addresses, even on a malformed link. Only hardware
    /// accessed bits and the dirty bits of leaves may differ from creation.
    pub fn validate(&self, memory: &dyn FrameMemory) -> bool {
        for pair in self.tables.windows(2) {
            let Some(table) = memory.frame(pair[0]) else {
                return false;
            };
            if table[0] & !ACCESSED != pair[1] | LINK {
                return false;
            }
        }
        let Some(pd) = memory.frame(self.tables[2]) else {
            return false;
        };
        let first = (self.layout.base / PAGE_SIZE_2M) as usize;
        let count = (self.layout.size / PAGE_SIZE_2M) as usize;
        (first..first + count)
            .all(|i| pd[i] & !(ACCESSED | DIRTY) == (i as u64 * PAGE_SIZE_2M) | SUPERVISOR_2M)
    }

    /// Return the three table frames exactly once. All CPUs must have
    /// switched away, with no future user entry or stale translation, and
    /// other private mappings must already have been released. Never
    /// separately free a frame owned by this handle. This consumes the
    /// handle and never walks possibly damaged links or frees APP pages.
    ///
    /// ```compile_fail,E0382
    /// fn release_twice(root: orbita_mm::paging::DirectRoot) {
    ///     root.release();
    ///     root.release();
    /// }
    /// ```
    pub fn release(self) {
        self.release_with(&PERSISTENT_FRAMES);
    }

    fn release_with(self, frames: &Pool) {
        let mut guard = frames.lock();
        let pool = guard.as_mut().expect("installed persistent pool");
        give_back(pool, &self.tables);
    }
}

// A large-page root has fixed inline storage. The original 4 KiB path
// retains its caller-owned PT list and its original lifecycle.
enum Tables<'a> {
    Small(&'a mut Vec<u64>),
    Large(&'a mut [u64; DirectRoot::TABLE_COUNT]),
}

fn give_back(pool: &mut PersistentFrameAllocator, tables: &[u64]) {
    for &at in tables {
        let released = pool.free_frame(PageFrame {
            start: PhysAddr(at),
        });
        debug_assert!(released);
    }
}

pub(super) fn table_count(layout: UserSpaceLayout) -> Option<usize> {
    if !layout.is_valid()
        || layout.base == 0
        || !layout.size.is_multiple_of(PAGE_SIZE_2M)
        || layout.base.checked_add(layout.size)? > 1 << 30
    {
        return None;
    }
    Some(DirectRoot::TABLE_COUNT + (layout.size / PAGE_SIZE_2M) as usize)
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
    frames: &Pool,
    memory: &dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    tables: &mut Vec<u64>,
) -> Option<u64> {
    if !tables.is_empty() {
        return None;
    }
    let root = build(frames, memory, source, layout, Tables::Small(tables));
    if root.is_none() {
        tables.clear();
    }
    root
}

fn build(
    frames: &Pool,
    memory: &dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    output: Tables<'_>,
) -> Option<u64> {
    let count = table_count(layout)?;
    let large = matches!(output, Tables::Large(_));
    let window = layout.base..layout.base + layout.size;
    if source == 0 || source & !ADDR_MASK != 0 || (large && window.contains(&source)) {
        return None;
    }
    // No calls into FrameMemory or the heap while holding the pool lock.
    let child = |entry: u64, parent: u64| {
        let address = entry & ADDR_MASK;
        (entry & (LINK | HUGE) == LINK
            && address != 0
            && address != source
            && address != parent
            && (!large || (entry & !(ADDR_MASK | ACCESSED) == LINK && !window.contains(&address))))
        .then_some(address)
    };
    let root = memory.frame(source)?;
    let pdpt_at = child(root[0], source)?;
    let pdpt = memory.frame(pdpt_at)?;
    let pd_at = child(pdpt[0], pdpt_at)?;
    let pd = memory.frame(pd_at)?;
    let tables: &mut [u64] = match output {
        Tables::Small(list) => {
            list.try_reserve_exact(count).ok()?;
            list.resize(count, 0);
            list
        }
        Tables::Large(chain) => chain,
    };

    let mut guard = frames.lock();
    let pool = guard.as_mut()?;
    let issued = pool.take_batch(tables);
    if issued != tables.len()
        || tables.iter().any(|&at| {
            at == 0
                || at & !ADDR_MASK != 0
                || [source, pdpt_at, pd_at].contains(&at)
                || window.contains(&at)
        })
    {
        give_back(pool, &tables[..issued]);
        return None;
    }

    // Every fallible operation is complete. Fill children before parents,
    // replacing inherited APP links in the same pass as the low-PD filter.
    let first = (layout.base / PAGE_SIZE_2M) as usize;
    let pts = &tables[DirectRoot::TABLE_COUNT..];
    let end = (window.end / PAGE_SIZE_2M) as usize;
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
            if !(first..end).contains(&i) {
                fixed::inherited(i, pd[i])
            } else if large {
                (i as u64 * PAGE_SIZE_2M) | SUPERVISOR_2M
            } else {
                pts[i - first] | LINK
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
