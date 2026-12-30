//! Private low virtual window for non-relocatable x86-64 executables.
//! Defer unissued usable RAM and replace firmware ACPI holes with separate
//! backing pages in the borrower's root. Never expose or clear ACPI memory.
use super::alloc::vec::Vec;
use super::sparse::Protection;
use super::{ADDR_MASK, ENTRIES, FrameMemory, HUGE, NO_EXEC, PAGE_SIZE_2M, PRESENT, USER, WRITABLE};
use crate::{
    MemoryRegion, MemoryRegionKind, PAGE_SIZE, PERSISTENT_FRAMES, PersistentFrameAllocator,
    PhysAddr,
};
const SIZE: u64 = PAGE_SIZE_2M;
/// First eligible byte above the firmware and low-memory bootstrap.
pub const BASE: u64 = SIZE;
/// Exclusive limit well below the native app window.
pub const END: u64 = 160 << 20;
/// Page tables required for a borrowed low address range.
pub const TABLES: usize = ((END - BASE) / SIZE) as usize;
const FIRST: usize = (BASE / SIZE) as usize;
const PRIVATE: u64 = 1 << 9;
const MAP: u64 = PRESENT | WRITABLE | USER | PRIVATE;
const MAX_SHADOW: u64 = 4 << 20;

mod branch;
#[cfg(feature = "compact-fixed")]
mod compact;
#[cfg(feature = "compact-fixed")]
pub use compact::SingleTable;
#[cfg(feature = "console-image")]
mod image;
#[cfg(feature = "console-image")]
pub use image::Initial;

impl PersistentFrameAllocator {
    /// Validate before altering the frame walk. Keep ACPI descriptors in
    /// place and move only still-unissued, page-aligned usable slices.
    pub(crate) fn defer_fixed(&mut self) {
        let mut cursor = BASE;
        let mut shadow = 0;
        let mut count = 0;
        let original = self.region_count;
        for (i, region) in self.regions[..original].iter().copied().enumerate() {
            let Some(end) = region.start.0.checked_add(region.len_bytes) else {
                return;
            };
            let lo = region.start.0.max(BASE);
            let hi = end.min(END);
            if lo >= hi {
                continue;
            }
            if lo != cursor || (lo | hi) & (PAGE_SIZE as u64 - 1) != 0 {
                return;
            }
            match region.kind {
                MemoryRegionKind::Usable => {
                    if i < self.region_index || (i == self.region_index && self.next_addr > lo) {
                        return;
                    }
                    count += 1;
                }
                MemoryRegionKind::Acpi => shadow += hi - lo,
                _ => return,
            }
            cursor = hi;
        }
        if cursor != END
            || shadow > MAX_SHADOW
            || count == 0
            || original + count + 1 > self.regions.len()
        {
            return;
        }

        // At most one additional fragment can extend past END. Walk it
        // before the deferred slices. Preserve bootstrap cursor indices.
        let mut tail = original + 1;
        for i in 0..original {
            let region = self.regions[i];
            let lo = region.start.0.max(BASE);
            let hi = region.end().0.min(END);
            if region.kind != MemoryRegionKind::Usable || lo >= hi {
                continue;
            }
            self.regions[i].len_bytes = lo - region.start.0;
            if region.end().0 > hi {
                self.regions[original] = MemoryRegion {
                    start: PhysAddr(hi),
                    len_bytes: region.end().0 - hi,
                    kind: MemoryRegionKind::Usable,
                };
            }
            self.regions[tail] = MemoryRegion {
                start: PhysAddr(lo),
                len_bytes: hi - lo,
                kind: MemoryRegionKind::Usable,
            };
            tail += 1;
        }
        self.region_count = tail;
        self.fixed_index = Some((original + 1, tail));
    }
    fn borrow_fixed(&mut self) -> bool {
        let Some((start, end)) = self.fixed_index else {
            return false;
        };
        if self.region_count != end
            || self.region_index > start
            || (self.region_index == start && self.next_addr > self.regions[start].start.0)
        {
            return false;
        }
        self.region_count = start;
        self.recount_later();
        true
    }
    fn return_fixed(&mut self) {
        let (start, end) = self.fixed_index.expect("leased low frames");
        debug_assert_eq!(start, self.region_count);
        self.region_count = end;
        self.recount_later();
    }
    fn shadow_pages(&self) -> Option<Vec<u64>> {
        let (start, end) = self.fixed_index?;
        let mut pages = Vec::new();
        let mut at = BASE;
        for region in &self.regions[start..end] {
            let gap = (at..region.start.0).step_by(PAGE_SIZE);
            pages.try_reserve(gap.size_hint().0).ok()?;
            pages.extend(gap);
            at = region.end().0;
        }
        let gap = (at..END).step_by(PAGE_SIZE);
        pages.try_reserve(gap.size_hint().0).ok()?;
        pages.extend(gap);
        Some(pages)
    }
}

/// Exclusive physical ownership. Drop only after revoking all user mappings.
pub struct Lease(Vec<u64>);
impl Lease {
    /// Acquire the fixed footprint including replacement pages without
    /// reducing the COW reserve.
    pub fn acquire(reserve: u64) -> Option<Self> {
        let mut guard = PERSISTENT_FRAMES.lock();
        let pool = guard.as_mut()?;
        if pool.available() < reserve.checked_add((END - BASE) / PAGE_SIZE as u64)? {
            return None;
        }
        let pages = pool.shadow_pages()?;
        pool.borrow_fixed().then_some(pages).map(Self)
    }
    /// Required table frames plus private backing for firmware holes.
    pub fn frame_count(&self) -> usize {
        TABLES + self.0.len()
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(pool) = PERSISTENT_FRAMES.lock().as_mut() {
            pool.return_fixed()
        }
    }
}

fn directory(mem: &dyn FrameMemory, root: u64) -> Option<u64> {
    let mut f = root;
    for _ in 0..2 {
        let e = mem.frame(f)?[0];
        if e & (HUGE | USER | PRESENT | WRITABLE) != (PRESENT | USER | WRITABLE)
            || e & ADDR_MASK == 0
        {
            return None;
        }
        f = e & ADDR_MASK;
    }
    Some(f)
}
/// Never propagate a private low page table into a fresh user root.
pub(super) fn inherited(index: usize, value: u64) -> u64 {
    if (FIRST..FIRST + TABLES).contains(&index) && value & (MAP | HUGE) == MAP {
        (index as u64 * SIZE) | PRESENT | WRITABLE | HUGE
    } else {
        value
    }
}

/// A temporary overlay using one supervisor-only 4 KiB table per 2 MiB.
pub struct Overlay {
    dir: u64,
    slots: Vec<(u64, u64)>,
    shadows: Vec<(u64, u64)>,
    // Only the first overlay may use the physical identity window. Further
    // branches own every committed page, including normally usable RAM.
    independent: bool,
}

impl Overlay {
    /// Build from existing huge supervisor identity mappings. The caller
    /// owns `frames` and the stopped root and holds the lease throughout.
    pub fn attach(
        mem: &mut dyn FrameMemory,
        root: u64,
        frames: &[u64],
        lease: &Lease,
    ) -> Option<Self> {
        Self::build(mem, root, frames, &lease.0)
    }
    // Stopped-root tests supply page-aligned host backing for low pages.
    #[cfg(test)]
    pub(super) fn test_build(
        mem: &mut dyn FrameMemory,
        root: u64,
        frames: &[u64],
        gaps: &[u64],
    ) -> Option<Self> {
        Self::build(mem, root, frames, gaps)
    }
    fn build(mem: &mut dyn FrameMemory, root: u64, frames: &[u64], gaps: &[u64]) -> Option<Self> {
        Self::build_tables::<TABLES>(mem, root, frames, gaps, 0)
    }

    fn build_tables<const COUNT: usize>(
        mem: &mut dyn FrameMemory,
        root: u64,
        frames: &[u64],
        gaps: &[u64],
        offset: usize,
    ) -> Option<Self> {
        if COUNT == 0
            || offset.checked_add(COUNT)? > TABLES
            || frames.len() != COUNT.checked_add(gaps.len())?
            || frames
                .iter()
                .any(|&f| f == 0 || f & !ADDR_MASK != 0 || (BASE..END).contains(&f))
        {
            return None;
        }
        let (frames, extra) = frames.split_at(COUNT);
        let mut shadows = Vec::new();
        shadows.try_reserve_exact(gaps.len()).ok()?;
        shadows.extend(gaps.iter().copied().zip(extra.iter().copied()));
        let mut gap = 0;
        let dir = directory(mem, root)?;
        let mut slots = super::alloc::vec::Vec::new();
        slots.try_reserve_exact(COUNT).ok()?;
        // Every original low PDE must remain a supervisor identity mapping,
        // including the ones left unsplit by the one-table console path.
        for i in 0..TABLES {
            let base = BASE + i as u64 * SIZE;
            let old = mem.frame(dir)?[FIRST + i];
            if old & ADDR_MASK != base
                || old & (HUGE | USER | PRESENT | WRITABLE) != (HUGE | PRESENT | WRITABLE)
            {
                return None;
            }
            if !(offset..offset + COUNT).contains(&i) {
                continue;
            }
            let f = frames[i - offset];
            let table = mem.frame_mut(f)?;
            for (j, e) in table.iter_mut().enumerate() {
                let at = base + j as u64 * PAGE_SIZE as u64;
                let backing = if gaps.get(gap) == Some(&at) {
                    gap += 1;
                    extra[gap - 1]
                } else {
                    at
                };
                *e = backing | PRESENT | WRITABLE
            }
            slots.push((old, f));
        }
        if gap != gaps.len() {
            return None;
        }
        let map = Self {
            dir,
            slots,
            shadows,
            independent: false,
        };
        map.show(mem, true);
        Some(map)
    }
    // A nonempty, contiguous set of validated huge identity leaves.
    // Keep the saved addresses private even while the directory is visible.
    fn base(&self) -> u64 {
        #[cfg(feature = "compact-fixed")]
        if self.slots.len() == 1 {
            return self.slots[0].0 & ADDR_MASK;
        }
        BASE
    }

    /// Temporarily hide the leased window for nested launches or restore it
    /// on return. The owning CPU must invalidate the root after this call.
    pub fn show(&self, mem: &mut dyn FrameMemory, show: bool) {
        let dir = mem.frame_mut(self.dir).expect("active leased directory");
        let first = (self.base() / SIZE) as usize;
        for (i, &(original, f)) in self.slots.iter().enumerate() {
            dir[first + i] = if show { f | MAP } else { original };
        }
    }
    /// Take back all owned table frames after detaching the window.
    pub fn into_frames(self) -> impl Iterator<Item = u64> {
        self.slots.into_iter().chain(self.shadows).map(|(_, f)| f)
    }
    fn slot(&self, at: u64) -> Option<(u64, usize)> {
        let index = at.checked_sub(self.base())? / SIZE;
        Some((
            self.slots.get(index as usize)?.1,
            (at as usize / PAGE_SIZE) % ENTRIES,
        ))
    }

    /// Allocate new leaves after zeroing, preserving data on protection
    /// changes. Range and ownership checks precede every memory mutation.
    pub fn set(
        &self,
        mem: &mut dyn FrameMemory,
        start: u64,
        len: u64,
        op: Operation,
    ) -> Option<()> {
        // Validate W^X before clearing an identity page or changing any leaf.
        let bits = match op {
            Operation::Commit(prot) | Operation::Protect(prot) => prot.flags()?,
            Operation::Release => PRESENT | WRITABLE,
        };
        if self.independent && matches!(op, Operation::Commit(_)) {
            return None;
        }
        if start < BASE || len == 0 || len > SIZE || (start | len) & (PAGE_SIZE as u64 - 1) != 0 {
            return None;
        }
        let end = start.checked_add(len).filter(|&n| n <= END)?;
        #[cfg(feature = "compact-fixed")]
        if self.single() && (start < self.base() || end > self.base() + SIZE) {
            return None;
        }
        let range = (start..end).step_by(PAGE_SIZE);
        for at in range.clone() {
            let (f, i) = self.slot(at)?;
            let entry = mem.frame(f)?[i];
            let frame = self
                .shadows
                .binary_search_by_key(&at, |p| p.0)
                .map_or(at, |index| self.shadows[index].1);
            if entry & ADDR_MASK != frame {
                return None;
            }
            match op {
                Operation::Commit(_) if entry & PRIVATE != 0 || mem.frame(frame).is_none() => {
                    return None;
                }
                Operation::Protect(_) if entry & PRIVATE == 0 => return None,
                _ => {}
            }
        }
        for at in range {
            let (f, i) = self.slot(at)?;
            let frame = mem.frame(f)?[i] & ADDR_MASK;
            if matches!(op, Operation::Commit(_)) {
                mem.frame_mut(frame)?.fill(0);
            }
            mem.frame_mut(f)?[i] = frame | bits;
        }
        Some(())
    }
}

/// How to update the requested identity-mapped pages.
#[derive(Clone, Copy)]
pub enum Operation {
    /// Commit fresh zeroed data with the specified user permissions.
    Commit(Protection),
    /// Change a committed page's permissions only.
    Protect(Protection),
    /// Revoke user access while keeping the physical lease.
    Release,
}

fn user_leaf(mem: &dyn FrameMemory, root: u64, at: u64) -> Option<u64> {
    if !(BASE..END).contains(&at) {
        return None;
    }
    let dir = mem.frame(directory(mem, root)?)?;
    let entry = dir[(at / SIZE) as usize];
    if entry & (MAP | HUGE) != MAP || entry & ADDR_MASK == 0 {
        return None;
    }
    let table = mem.frame(entry & ADDR_MASK)?;
    let leaf = table[at as usize / PAGE_SIZE % ENTRIES];
    let needed = PRIVATE | USER | PRESENT;
    (leaf & needed == needed && leaf & ADDR_MASK != 0).then_some(leaf)
}

/// Check for a committed user page, never a supervisor identity mapping.
pub fn accessible(mem: &dyn FrameMemory, root: u64, at: u64) -> bool {
    user_leaf(mem, root, at).is_some()
}

/// Check an isolated command's resume address against a read-only executable leaf.
pub fn executable(mem: &dyn FrameMemory, root: u64, at: u64) -> bool {
    user_leaf(mem, root, at).is_some_and(|entry| entry & (WRITABLE | NO_EXEC) == 0)
}

/// Check every leaf of an unaligned user buffer, including the last byte.
/// Calls inspect at most one 2 MiB chunk at a time.
pub fn permits(mem: &dyn FrameMemory, root: u64, at: u64, len: u64, write: bool) -> bool {
    if at < BASE || len == 0 || len > SIZE {
        return false;
    }
    let Some(end) = at.checked_add(len).filter(|n| *n <= END) else { return false };
    let first = at & !(PAGE_SIZE as u64 - 1);
    (first..end).step_by(PAGE_SIZE).all(|page| {
        user_leaf(mem, root, page).is_some_and(|entry| !write || entry & WRITABLE != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::super::alloc::vec;
    use super::*;

    fn region(start: u64, end: u64) -> MemoryRegion {
        MemoryRegion {
            start: PhysAddr(start),
            len_bytes: end - start,
            kind: MemoryRegionKind::Usable,
        }
    }

    #[test]
    fn only_untouched_usable_ram_can_be_claimed() {
        let range = region(BASE - 4096, END + 4096);
        for (r, cursor) in [
            (region(BASE, END - 4096), 0),
            (range, BASE + 4096),
            (
                MemoryRegion {
                    kind: MemoryRegionKind::Kernel,
                    ..range
                },
                0,
            ),
        ] {
            let mut pool = PersistentFrameAllocator::new(&[r], 0, cursor);
            assert!(!pool.borrow_fixed());
        }
        let mut pool =
            PersistentFrameAllocator::new(&[range, region(BASE + 1024, END - 4096)], 0, 0);
        assert!(!pool.borrow_fixed());
    }
    #[test]
    fn normal_frames_still_reach_the_window_but_never_overlap_a_lease() {
        let mut pool = PersistentFrameAllocator::new(&[region(BASE - 4096, END + 4096)], 0, 0);
        let pages = (END - BASE) / 4096;
        assert_eq!(pool.available(), pages + 2);
        assert_eq!(pool.bump().unwrap().start.0, BASE - 4096);
        assert_eq!(pool.bump().unwrap().start.0, END);
        assert!(pool.borrow_fixed());
        assert!(!pool.borrow_fixed());
        assert_eq!(pool.available(), 0);
        assert!(pool.bump().is_none());
        pool.return_fixed();
        assert_eq!(pool.available(), pages);
        assert_eq!(pool.bump().unwrap().start.0, BASE);
        assert!(!pool.borrow_fixed());
    }
    #[test]
    fn fixed_lease_updates_capacity_before_and_after_moving_to_the_next_region() {
        let step = PAGE_SIZE as u64;
        let mut pool = PersistentFrameAllocator::new(&[
            region(BASE - step, BASE + step),
            region(BASE + step, END + step),
            region(END + 2 * step, END + 3 * step),
        ], 0, 0);
        let pages = (END - BASE) / step;
        assert_eq!(pool.available(), pages + 3);
        for expected in [3, 2, 1] {
            assert!(pool.borrow_fixed());
            assert_eq!(pool.available(), expected);
            assert!(pool.bump().is_some());
            assert_eq!(pool.available(), expected - 1);
            pool.return_fixed();
            assert_eq!(pool.available(), pages + expected - 1);
        }
        assert!(pool.borrow_fixed());
        assert_eq!(pool.bump(), None);
        assert_eq!(pool.available(), 0);
        pool.return_fixed();
        assert_eq!(pool.bump().unwrap().start.0, BASE);
        assert!(!pool.borrow_fixed());
        assert_eq!(pool.available(), pages - 1);
    }

    #[test]
    fn fragmented_window_never_allocates_firmware_pages() {
        let step = PAGE_SIZE as u64;
        let mut regions = [
            region(BASE - step, BASE + step),
            region(BASE + step, BASE + 3 * step),
            region(BASE + 3 * step, END - step),
            region(END - step, END),
            region(END, END + step),
        ];
        regions[1].kind = MemoryRegionKind::Acpi;
        regions[3].kind = MemoryRegionKind::Acpi;
        let mut pool = PersistentFrameAllocator::new(&regions, 0, BASE - step);
        assert_eq!(
            pool.shadow_pages(),
            Some(vec![BASE + step, BASE + step * 2, END - step])
        );
        assert!(pool.borrow_fixed());
        assert_eq!(pool.available(), 2);
        assert_eq!(pool.bump().unwrap().start.0, BASE - step);
        assert_eq!(pool.bump().unwrap().start.0, END);
        assert!(pool.bump().is_none());
        pool.return_fixed();
        assert_eq!(pool.bump().unwrap().start.0, BASE);
        assert_eq!(pool.bump().unwrap().start.0, BASE + 3 * step);
        assert!(!pool.borrow_fixed());
        for kind in [
            MemoryRegionKind::Kernel,
            MemoryRegionKind::Mmio,
            MemoryRegionKind::Reserved,
        ] {
            regions[1].kind = kind;
            let mut pool = PersistentFrameAllocator::new(&regions, 0, 0);
            assert!(!pool.borrow_fixed());
        }
    }

    struct Ram(Vec<[u64; ENTRIES]>);
    impl FrameMemory for Ram {
        fn alloc_frame(&mut self) -> Option<u64> {
            None
        }
        fn frame_mut(&mut self, f: u64) -> Option<&mut [u64; ENTRIES]> {
            self.0.get_mut(f as usize / PAGE_SIZE)
        }
        fn frame(&self, f: u64) -> Option<&[u64; ENTRIES]> {
            self.0.get(f as usize / PAGE_SIZE)
        }
    }
    #[test]
    fn isolated_overlay_checks_complete_buffers_and_never_resumes_on_data() {
        let mut ram = Ram(vec![[0; ENTRIES]; 516]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = (i as u64 * SIZE) | PRESENT | WRITABLE | HUGE;
        }
        let frames = |start| (start..start + TABLES).map(|i| (i * PAGE_SIZE) as u64).collect::<Vec<_>>();
        let original = ram.0[2];
        let isolate = Protection::isolated;
        let parent = Overlay::build(&mut ram, 0, &frames(3), &[]).unwrap();
        ram.0[512][0] = 128;
        for rights in [6, 7, 8, u64::MAX] {
            assert!(parent.set(&mut ram, BASE, 8192, Operation::Commit(isolate(rights))).is_none());
        }
        assert_eq!(ram.0[512][0], 128);
        assert!(!permits(&ram, 0, BASE, 1, false));
        parent.set(&mut ram, BASE, 8192, Operation::Commit(isolate(3))).unwrap();
        assert_eq!(ram.0[512][0], 0);
        assert!(!executable(&ram, 0, BASE));
        assert!(permits(&ram, 0, BASE + 4095, 2, true));
        assert!(!permits(&ram, 0, BASE + 8191, 2, false));
        for (addr, len) in [(0, 1), (BASE - 1, 2), (END - 1, 2), (BASE, 0), (BASE, SIZE + 1), (u64::MAX, 1)] {
            assert!(!permits(&ram, 0, addr, len, false));
        }
        parent.set(&mut ram, BASE, 4096, Operation::Protect(isolate(5))).unwrap();
        parent.set(&mut ram, BASE + 4096, 4096, Operation::Protect(isolate(1))).unwrap();
        assert!(executable(&ram, 0, BASE + 4095));
        assert!(!executable(&ram, 0, BASE + 4096));
        assert!(permits(&ram, 0, BASE, 8192, false));
        assert!(!permits(&ram, 0, BASE + 4095, 2, true));
        assert!(parent.set(&mut ram, BASE, 8192, Operation::Protect(isolate(7))).is_none());
        assert!(executable(&ram, 0, BASE));
        assert!(!executable(&ram, 0, BASE + 4096));

        let mut child = Overlay::detached(&mut ram, 0, &frames(100), Some(&parent)).unwrap();
        let data = [(301 * PAGE_SIZE) as u64, (302 * PAGE_SIZE) as u64];
        child.populate(&mut ram, BASE, 8192, &data, isolate(0), Some(&parent)).unwrap();
        child.show(&mut ram, true);
        assert!(executable(&ram, 0, BASE));
        assert!(!executable(&ram, 0, BASE + 4096));
        assert_eq!(child.reclaim(&mut ram, BASE, 8192), Some(data.to_vec()));
        assert!(!permits(&ram, 0, BASE, 1, false));
        assert!(child.populate(&mut ram, BASE, 8192, &data, isolate(7), None).is_none());
        child.populate(&mut ram, BASE, 8192, &data, isolate(3), None).unwrap();
        assert!(permits(&ram, 0, BASE, 8192, true));
        assert!(!executable(&ram, 0, BASE + 1));
        child.set(&mut ram, BASE + 4096, 4096, Operation::Protect(isolate(0))).unwrap();
        assert!(!permits(&ram, 0, BASE + 4095, 2, false));
        parent.show(&mut ram, true);
        assert!(executable(&ram, 0, BASE + 4095));
        parent.show(&mut ram, false);
        assert_eq!(ram.0[2], original);
        assert!(!accessible(&ram, 0, BASE));
        assert!(!executable(&ram, 0, BASE));
    }

    #[cfg(feature = "compact-fixed")]
    #[test]
    fn one_table_keeps_the_rest_supervisor_only_and_cannot_be_branched() {
        let mut ram = Ram(vec![[0; ENTRIES]; 516]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = i as u64 * SIZE | PRESENT | WRITABLE | HUGE;
        }
        let original = ram.0[2];
        let frames = (3..3 + TABLES)
            .map(|i| (i * PAGE_SIZE) as u64)
            .collect::<Vec<_>>();
        let rw = Operation::Commit(Protection::isolated(3));
        for base in [BASE, BASE + SIZE, END - SIZE] {
            let one = || SingleTable::test_plan(base, &[]).unwrap();
            let other = if base == BASE {
                FIRST + TABLES - 1
            } else {
                FIRST
            };
            ram.0[2][other] |= USER;
            let bad = ram.0[2];
            assert!(one().attach(&mut ram, 0, &frames[..1]).is_none());
            assert_eq!(ram.0[2], bad);
            ram.0[2] = original;
            assert_eq!(one().frame_count(), 1);
            assert!(one().attach(&mut ram, 0, &[BASE]).is_none());
            assert!(one().attach(&mut ram, 0, &frames[..2]).is_none());
            let mut child = Overlay::detached(&mut ram, 0, &frames[0..TABLES], None).unwrap();
            let table = (100 * PAGE_SIZE) as u64;
            assert!(
                SingleTable::test_plan(base, &[base])
                    .unwrap()
                    .attach(&mut ram, 0, &[table, table])
                    .is_none()
            );
            assert_eq!(ram.0[2], original);
            let map = one().attach(&mut ram, 0, &[table]).unwrap();
            assert!(map.single());
            assert!(!map.is_branch());
            assert_eq!(ram.0[2][other], original[other]);
            let leaf = ram.0[100];
            for at in [base - 4096, base + SIZE] {
                for op in [
                    rw,
                    Operation::Release,
                    Operation::Protect(Protection::isolated(5)),
                ] {
                    assert!(map.set(&mut ram, at, 4096, op).is_none());
                }
            }
            assert!(
                map.set(&mut ram, base + SIZE - 4096, 8192, Operation::Release)
                    .is_none()
            );
            assert_eq!(ram.0[100], leaf);
            if base == BASE {
                ram.0[512].fill(123);
                map.set(&mut ram, base, 4096, rw).unwrap();
                assert_eq!(ram.0[512], [0; ENTRIES]);
                assert!(permits(&ram, 0, base, 4096, true));
                assert!(!executable(&ram, 0, base));
            }
            assert!(Overlay::detached(&mut ram, 0, &frames, Some(&map)).is_none());
            let out = [(300 * PAGE_SIZE) as u64];
            assert!(
                child
                    .populate(
                        &mut ram,
                        base,
                        4096,
                        &out,
                        Protection::isolated(1),
                        Some(&map)
                    )
                    .is_none()
            );
            map.show(&mut ram, false);
            assert_eq!(ram.0[2], original);
            assert_eq!(map.into_frames().collect::<Vec<_>>(), [table]);
        }
    }

    #[test]
    fn fixed_branches_copy_only_mapped_leaves_and_never_share_writable_backing() {
        let mut ram = Ram(vec![[0; ENTRIES]; 516]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = i as u64 * SIZE | PRESENT | WRITABLE | HUGE;
        }
        let frames = |start| (start..start + TABLES).map(|i| (i * PAGE_SIZE) as u64).collect::<Vec<_>>();
        let original = ram.0[2];
        let parent = Overlay::build(&mut ram, 0, &frames(3), &[]).unwrap();
        parent.set(&mut ram, BASE, 8192, Operation::Commit(3.into())).unwrap();
        parent.set(&mut ram, BASE, 4096, Operation::Protect(1.into())).unwrap();
        ram.0[512][0] = 123;
        ram.0[513][0] = 234;
        let saved = ram.0[2];
        let mut child = Overlay::detached(&mut ram, 0, &frames(100), Some(&parent)).unwrap();
        let data = [(301 * PAGE_SIZE) as u64, (302 * PAGE_SIZE) as u64];
        assert_eq!(child.branch_count(BASE, 8192), Some(2));
        assert_eq!(child.branch_count(BASE, 0), None);
        assert_eq!(child.branch_count(END - 4096, 8192), None);
        assert_eq!(child.branch_count(BASE, SIZE + 4096), None);
        assert_eq!(child.branch_count(BASE + 1, 4096), None);
        assert!(child.set(&mut ram, BASE, 4096, Operation::Commit(3.into())).is_none());
        assert!(child.populate(&mut ram, BASE, 8192, &[data[0], BASE], 0, Some(&parent)).is_none());
        assert!(child.populate(&mut ram, BASE + 4096, 8192, &data, 0, Some(&parent)).is_none());
        assert_eq!(ram.0[100][0] & (USER | PRIVATE), 0);
        assert_eq!(ram.0[100][1] & (USER | PRIVATE), 0);
        assert_eq!(child.branch_count(BASE, 8192), Some(2));
        child.populate(&mut ram, BASE, 8192, &data, 0, Some(&parent)).unwrap();
        assert_eq!(child.branch_count(BASE, 4096), None);
        assert_eq!(ram.0[2], saved);
        assert_eq!(ram.0[301][0], 123);
        assert_eq!(ram.0[302][0], 234);
        assert_eq!(ram.0[100][0] & (WRITABLE | USER), USER);
        assert_eq!(ram.0[100][1] & (WRITABLE | USER), WRITABLE | USER);
        child.show(&mut ram, true);
        assert!(accessible(&ram, 0, BASE));
        ram.0[302][0] = 345;
        assert_eq!(ram.0[513][0], 234);
        assert!(child.reclaim(&mut ram, BASE, 1024).is_none());
        assert_eq!(child.reclaim(&mut ram, BASE, 4096).unwrap(), &data[..1]);
        assert!(!accessible(&ram, 0, BASE));
        assert!(accessible(&ram, 0, BASE + 4096));
        parent.show(&mut ram, true);
        assert_eq!(ram.0[2], saved);
        assert_eq!(ram.0[512][0], 123);
        let mut returned = frames(100);
        returned.push(data[1]);
        assert_eq!(child.into_frames().collect::<Vec<_>>(), returned);
        parent.show(&mut ram, false);
        assert_eq!(ram.0[2], original);
    }

    #[test]
    fn a_new_fixed_exec_never_zeros_firmware_or_an_inactive_program() {
        let mut ram = Ram(vec![[0; ENTRIES]; 515]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = i as u64 * SIZE | PRESENT | WRITABLE | HUGE;
        }
        let frames = (3..3 + TABLES).map(|i| (i * PAGE_SIZE) as u64).collect::<Vec<_>>();
        let data = [(301 * PAGE_SIZE) as u64, (302 * PAGE_SIZE) as u64];
        let mut next = Overlay::detached(&mut ram, 0, &frames, None).unwrap();
        next.show(&mut ram, true);
        ram.0[512].fill(123);
        ram.0[513].fill(456);
        ram.0[301].fill(789);
        ram.0[302].fill(987);
        next.populate(&mut ram, BASE + 4096, 4096, &data[1..], 3, None).unwrap();
        next.populate(&mut ram, BASE, 4096, &data[..1], 0, None).unwrap();
        assert_eq!(ram.0[301], [0; ENTRIES]);
        assert_eq!(ram.0[302], [0; ENTRIES]);
        assert!(!accessible(&ram, 0, BASE));
        next.set(&mut ram, BASE, 4096, Operation::Protect(5.into())).unwrap();
        assert!(accessible(&ram, 0, BASE));
        assert_eq!(ram.0[512], [123; ENTRIES]);
        assert_eq!(ram.0[513], [456; ENTRIES]);
        assert_eq!(next.reclaim(&mut ram, BASE, 8192).unwrap(), data);
        assert_eq!(next.into_frames().collect::<Vec<_>>(), frames);
    }

    #[test]
    fn acpi_is_never_exposed_or_cleared_when_guest_commits_its_virtual_page() {
        let mut ram = Ram(vec![[0; ENTRIES]; 514]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = i as u64 * SIZE | PRESENT | WRITABLE | HUGE;
        }
        let frames: Vec<_> = (3..=3 + TABLES).map(|i| (i * PAGE_SIZE) as u64).collect();
        let old = ram.0[2];
        let shadow = TABLES + 3;
        ram.0[shadow].fill(123);
        ram.0[512].fill(456);
        assert!(Overlay::build(&mut ram, 0, &frames[..TABLES], &[BASE]).is_none());
        let overlay = Overlay::build(&mut ram, 0, &frames, &[BASE]).unwrap();
        assert!(!accessible(&ram, 0, BASE));
        overlay
            .set(&mut ram, BASE, 8192, Operation::Commit(3.into()))
            .unwrap();
        assert!(accessible(&ram, 0, BASE + 1));
        assert_eq!(ram.0[3][0] & ADDR_MASK, (shadow * PAGE_SIZE) as u64);
        assert_eq!(ram.0[shadow], [0; ENTRIES]);
        ram.0[shadow][0] = 78;
        overlay
            .set(&mut ram, BASE, 4096, Operation::Protect(0.into()))
            .unwrap();
        assert!(!accessible(&ram, 0, BASE));
        assert_eq!(ram.0[shadow][0], 78);
        overlay
            .set(&mut ram, BASE, 4096, Operation::Release)
            .unwrap();
        assert_eq!(ram.0[512], [456; ENTRIES]);
        overlay.show(&mut ram, false);
        assert_eq!(ram.0[2], old);
        assert_eq!(overlay.into_frames().collect::<Vec<_>>(), frames);
    }

    #[test]
    fn borrowing_clears_bytes_and_hides_them_from_other_roots() {
        let mut ram = Ram(vec![[0; ENTRIES]; 514]);
        ram.0[0][0] = 4096 | 7;
        ram.0[1][0] = 8192 | 7;
        for i in FIRST..FIRST + TABLES {
            ram.0[2][i] = i as u64 * SIZE | PRESENT | WRITABLE | HUGE;
        }
        let frames: Vec<_> = (3..3 + TABLES).map(|i| (i * PAGE_SIZE) as u64).collect();
        let old = ram.0[2];
        ram.0[2][FIRST + 2] = 0;
        assert!(Overlay::build(&mut ram, 0, &frames, &[]).is_none());
        assert_eq!(ram.0[2][FIRST], old[FIRST]);
        ram.0[2] = old;
        ram.0[512][0] = 123;
        let overlay = Overlay::build(&mut ram, 0, &frames, &[]).unwrap();
        assert!(!accessible(&ram, 0, BASE));
        overlay
            .set(&mut ram, BASE, 4096, Operation::Commit(3.into()))
            .unwrap();
        assert_eq!(ram.0[512][0], 0);
        ram.0[512][0] = 47;
        assert!(accessible(&ram, 0, BASE + 1));
        assert!(!accessible(&ram, 0, BASE + 4096));
        assert!(
            overlay
                .set(&mut ram, BASE, 8192, Operation::Protect(0.into()))
                .is_none()
        );
        assert!(
            overlay
                .set(&mut ram, BASE, 4096, Operation::Commit(3.into()))
                .is_none()
        );
        overlay
            .set(&mut ram, BASE, 4096, Operation::Protect(0.into()))
            .unwrap();
        assert!(!accessible(&ram, 0, BASE));
        assert_eq!(ram.0[512][0], 47);
        overlay
            .set(&mut ram, BASE, 4096, Operation::Release)
            .unwrap();
        overlay
            .set(&mut ram, BASE, 4096, Operation::Commit(5.into()))
            .unwrap();
        assert_eq!(ram.0[512][0], 0);
        overlay.show(&mut ram, false);
        assert_eq!(ram.0[2], old);
        assert!(!accessible(&ram, 0, BASE));
    }
}
