//! 4-level x86_64 page tables (PML4 → PDPT → PD → PT).
//!
//! Stage-A building block: the mapper walks a page-table tree located in
//! an abstract "physical" memory ([`FrameMemory`]), so the logic is fully
//! host-testable. The kernel instantiates it over its real frame
//! allocator once paging is switched on (see `docs/stages/stage-a-*`).
//!
//! Layout constants per level: every table holds 512 entries; a
//! present entry stores `phys | flags`, where bit 63 = NX.

extern crate alloc;

use crate::PAGE_SIZE;

/// Number of entries in one page table.
pub const ENTRIES: usize = 512;

// Entry flag bits (x86_64).
pub const PRESENT: u64 = 1 << 0;
pub const WRITABLE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
pub const NO_EXEC: u64 = 1 << 63;
/// PS bit: marks a 2 MiB huge page in a PD entry.
pub const HUGE: u64 = 1 << 7;
/// Everything except the address bits and reserved — mask for flags.
pub const FLAGS_MASK: u64 = 0x000F_FFFF_0000_0FFF & !NO_EXEC | NO_EXEC;
/// Address part of a regular (4 KiB) entry.
pub const ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;
/// Address part of a 2 MiB huge entry (bits 13..20 are reserved).
pub const HUGE_ADDR_MASK: u64 = 0x000F_FFFF_FFE0_0000;
/// Size of one 2 MiB huge page.
pub const PAGE_SIZE_2M: u64 = 0x20_0000;

/// Canonical virtual address.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Virt(pub u64);

/// Physical address.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Phys(pub u64);

/// Page-table mapping failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapError {
    /// The virtual page is already mapped.
    AlreadyMapped,
    /// No free frame to build an intermediate table.
    FrameExhausted,
    /// `unmap`/`translate` hit a non-present entry.
    NotMapped,
}

/// Abstract backing store for page-table frames (one frame = one table).
///
/// `alloc_frame` returns a fresh zeroed frame; `frame_mut`/`frame`
/// address the frame's 512 entries.
pub trait FrameMemory {
    fn alloc_frame(&mut self) -> Option<u64>;
    fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]>;
    fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]>;
}

/// Source of application bytes for an address-space clone.
///
/// The kernel reads the identity-mapped APP region; host tests read a flat
/// byte arena. This keeps [`clone_user_address_space`] testable without real
/// paging hardware.
pub trait AppMemory {
    fn read(&self, virt: u64, out: &mut [u8]) -> bool;
}

/// Geometry of the ring-3 app region to clone.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct UserSpaceLayout {
    pub base: u64,
    pub size: u64,
}

impl UserSpaceLayout {
    /// App region must be 2 MiB aligned with a whole number of 4 KiB pages.
    pub fn is_valid(self) -> bool {
        self.base % PAGE_SIZE_2M == 0
            && self.size != 0
            && self.size % PAGE_SIZE as u64 == 0
    }
}

// Bound scratch on the 16 KiB syscall stack and avoid holding a reference
// to one table while borrowing another. Apply the filter before publication
// so that no private source slot is ever visible in the new root.
fn copy_filtered(
    memory: &mut dyn FrameMemory,
    src: u64,
    dst: u64,
    filter: impl Fn(usize, u64) -> u64,
) -> Option<()> {
    const WORDS: usize = 32;
    const _: () = assert!(ENTRIES.is_multiple_of(WORDS));
    let mut buffer = [0; WORDS];
    for i in (0..ENTRIES).step_by(WORDS) {
        let source = &memory.frame(src)?[i..i + WORDS];
        for (j, out) in buffer.iter_mut().enumerate() {
            *out = filter(i + j, source[j]);
        }
        memory.frame_mut(dst)?[i..i + WORDS].copy_from_slice(&buffer);
    }
    Some(())
}

fn inherited_root(index: usize, entry: u64, pdpt: u64) -> u64 {
    if index == 0 {
        pdpt | PRESENT | WRITABLE | USER
    } else if index == arena::SLOT || sparse::private(index, entry) {
        0
    } else {
        entry
    }
}

fn clone_low_chain(memory: &mut dyn FrameMemory, source_pml4: u64) -> Option<(u64, u64)> {
    let source_pdpt = memory.frame(source_pml4)?[0] & ADDR_MASK;
    if source_pdpt == 0 {
        return None;
    }
    let source_pd = memory.frame(source_pdpt)?[0] & ADDR_MASK;
    if source_pd == 0 {
        return None;
    }

    let new_pml4 = memory.alloc_frame()?;
    let new_pdpt = memory.alloc_frame()?;
    let new_pd = memory.alloc_frame()?;

    copy_filtered(memory, source_pd, new_pd, fixed::inherited)?;
    copy_filtered(memory, source_pdpt, new_pdpt, |index, entry| {
        if index == 0 { new_pd | PRESENT | WRITABLE | USER } else { entry }
    })?;
    copy_filtered(memory, source_pml4, new_pml4, |i, entry| inherited_root(i, entry, new_pdpt))?;

    Some((new_pml4, new_pd))
}

/// Copy-on-write mappings for the low application region.
pub mod cow;
/// A growable, per-process arena in a separate user PML4 slot.
pub mod arena;
pub mod sparse;
pub mod parked;
pub mod immutable;
pub mod fixed;
mod direct;
mod image;
pub use direct::{DirectRoot, map_direct_persistent};
pub use image::map_image_user_space;

/// Builds a fresh PML4 that clones the kernel's low-half chain and maps the
/// app region with private 4 KiB frames copied from `source`.
///
/// This is the Stage-1 enabler for fork/exec: the result has no shared
/// writable page-table frames with `source_pml4` inside the app region.
/// Intermediate/table allocation failures return None; already allocated
/// frames are not reclaimed by this design.
pub fn clone_user_address_space(
    memory: &mut dyn FrameMemory,
    source_pml4: u64,
    layout: UserSpaceLayout,
    source: &dyn AppMemory,
) -> Option<u64> {
    map_private_user_space(memory, source_pml4, layout, |memory, virt| {
        let frame = memory.alloc_frame()?;
        let destination = memory.frame_mut(frame)?;
        // SAFETY: the whole aligned page is exclusively borrowed for this copy.
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(destination.as_mut_ptr().cast::<u8>(), PAGE_SIZE)
        };
        source.read(virt, bytes).then_some(frame)
    })
}

/// Clone only the supervisors' mappings, allocating independent APP leaves.
/// `page` supplies an initialized, page-aligned, uniquely owned physical frame
/// per virtual page. Callers can track table and data allocations separately
/// for COW teardown. On failure both sets still belong to the caller.
pub fn map_private_user_space(
    memory: &mut dyn FrameMemory,
    source_pml4: u64,
    layout: UserSpaceLayout,
    page: impl FnMut(&mut dyn FrameMemory, u64) -> Option<u64>,
) -> Option<u64> {
    private_layout(memory, source_pml4, layout, USER, page)
}

/// Build a root for programs that run entirely outside the SDK reservation.
/// Only page-table frames are allocated. The identity leaves of the reserved
/// window remain supervisor-only from creation until the inactive root is
/// released by the scheduler. No APP frame belongs to the persistent pool.
/// The caller must pass the firmware-reserved SDK layout, never user input.
pub fn map_direct_user_space(
    memory: &mut dyn FrameMemory,
    source_pml4: u64,
    layout: UserSpaceLayout,
) -> Option<u64> {
    direct::table_count(layout)?;
    private_layout(memory, source_pml4, layout, 0, |_, address| Some(address))
}

fn private_layout(
    memory: &mut dyn FrameMemory,
    source_pml4: u64,
    layout: UserSpaceLayout,
    access: u64,
    mut page: impl FnMut(&mut dyn FrameMemory, u64) -> Option<u64>,
) -> Option<u64> {
    if !layout.is_valid() {
        return None;
    }
    let (new_pml4, new_pd) = clone_low_chain(memory, source_pml4)?;

    let first_index = (layout.base / PAGE_SIZE_2M) as usize;
    let end = layout.base.checked_add(layout.size)?;
    let last_index = ((end - 1) / PAGE_SIZE_2M) as usize;

    for index in first_index..=last_index {
        if index >= ENTRIES {
            return None;
        }
        let table = memory.alloc_frame()?;
        memory.frame_mut(new_pd)?[index] = table | PRESENT | WRITABLE | USER;
        let region_start = index as u64 * PAGE_SIZE_2M;
        let region_end = region_start + PAGE_SIZE_2M;
        let copy_start = layout.base.max(region_start);
        let copy_end = end.min(region_end);
        // Direct clients never request SDK frames. Both ends of the
        // supervisor-only identity reservation are 2 MiB aligned. Borrow
        // its table once, with no callback that could move the backing.
        if access == 0 {
            if copy_start != region_start || copy_end != region_end {
                return None;
            }
            for (slot, entry) in memory.frame_mut(table)?.iter_mut().enumerate() {
                *entry = (region_start + slot as u64 * PAGE_SIZE as u64) | PRESENT | WRITABLE;
            }
            continue;
        }
        let mut virt = copy_start;
        while virt < copy_end {
            let frame = page(memory, virt)?;
            if frame == 0 || frame & !ADDR_MASK != 0 {
                return None;
            }
            let table_entry = ((virt - region_start) / PAGE_SIZE as u64) as usize;
            memory.frame_mut(table)?[table_entry] =
                frame | PRESENT | WRITABLE | access;
            virt += PAGE_SIZE as u64;
        }
    }

    Some(new_pml4)
}

/// Page-table mapper rooted at a PML4 frame.
pub struct PageTableMapper {
    pub pml4_frame: u64,
}

/// Index of `virt` at the given level (0 = PML4, 3 = PT).
fn index_at(virt: Virt, level: usize) -> usize {
    ((virt.0 >> (12 + 9 * (3 - level))) & 0x1FF) as usize
}

impl PageTableMapper {
    /// Mapper over an existing PML4 frame (must be zeroed/valid).
    pub fn new(pml4_frame: u64) -> Self {
        Self { pml4_frame }
    }

    /// Map `virt → phys` with `flags` (flags are OR-ed into the entry).
    ///
    /// Creates intermediate tables lazily; leaf entries are created with
    /// `flags | PRESENT`. Intermediate entries get PRESENT | WRITABLE |
    /// USER so user pages are reachable.
    pub fn map_page(
        &mut self,
        mem: &mut dyn FrameMemory,
        virt: Virt,
        phys: Phys,
        flags: u64,
    ) -> Result<(), MapError> {
        let mut frame = self.pml4_frame;
        for level in 0..3 {
            // Read/decide first, mutate after — keeps the frame borrow short.
            let existing = {
                let table = mem.frame(frame).ok_or(MapError::FrameExhausted)?;
                table[index_at(virt, level)]
            };
            let next = if existing & PRESENT == 0 {
                let fresh = mem.alloc_frame().ok_or(MapError::FrameExhausted)?;
                let table = mem.frame_mut(frame).ok_or(MapError::FrameExhausted)?;
                table[index_at(virt, level)] = fresh | PRESENT | WRITABLE | USER;
                fresh
            } else {
                existing & !FLAGS_MASK
            };
            frame = next;
        }
        let table = mem.frame_mut(frame).ok_or(MapError::FrameExhausted)?;
        let slot = &mut table[index_at(virt, 3)];
        if *slot & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        *slot = phys.0 | flags | PRESENT;
        Ok(())
    }

    /// Remove user access from a reservation while keeping the supervisor
    /// translation available. Already hidden identity leaves of a direct
    /// root are accepted. Missing and large pages are never eligible.
    /// The caller owns a stopped root and must invalidate stale translations.
    pub fn hide_user_pages(&self, mem: &mut dyn FrameMemory, start: Virt, len: u64) -> Option<()> {
        self.restrict_leaves(mem, start, len, true, |flags| flags & !USER)
    }

    /// Enforce non-executable user data after applying the final write
    /// protection. The owner must enable EFER.NXE before using these pages
    /// and invalidate stale translations before resuming the process.
    pub fn deny_execute(&self, mem: &mut dyn FrameMemory, start: Virt, len: u64) -> Option<()> {
        self.restrict_leaves(mem, start, len, false, |flags| flags | NO_EXEC)
    }

    fn restrict_leaves(
        &self,
        mem: &mut dyn FrameMemory,
        start: Virt,
        len: u64,
        hidden: bool,
        change: impl Fn(u64) -> u64,
    ) -> Option<()> {
        let end = start.0.checked_add(len)?;
        if len == 0 || (start.0 | len) & (PAGE_SIZE as u64 - 1) != 0 || end > 1 << 47 {
            return None;
        }
        // Walk the parent chain once per leaf table, including partial
        // first and last tables on either side of a PML4 boundary.
        let first_table = start.0 & !(PAGE_SIZE_2M - 1);
        let runs = (first_table..end).step_by(PAGE_SIZE_2M as usize).map(|base| {
            let at = Virt(base.max(start.0));
            let limit = (end - base).min(PAGE_SIZE_2M) / PAGE_SIZE as u64;
            (at, index_at(at, 3)..limit as usize)
        });
        let table = |memory: &dyn FrameMemory, va| {
            let mut frame = self.pml4_frame;
            for level in 0..3 {
                let entry = memory.frame(frame)?[index_at(va, level)];
                if entry & (PRESENT | USER | HUGE) != PRESENT | USER {
                    return None;
                }
                frame = entry & ADDR_MASK;
            }
            Some(frame)
        };
        // Validate every leaf even if the whole reservation is already
        // hidden. A direct root then needs no mutable table access.
        let mut needs_update = false;
        for (va, slots) in runs.clone() {
            let pt = table(mem, va)?;
            for (i, &leaf) in mem.frame(pt)?[slots].iter().enumerate() {
                let at = va.0 + i as u64 * PAGE_SIZE as u64;
                if leaf & PRESENT == 0 || (leaf & USER == 0 && !(hidden && leaf & ADDR_MASK == at)) {
                    return None;
                }
                needs_update |= change(leaf) != leaf;
            }
        }
        if !needs_update {
            return Some(());
        }
        for (va, slots) in runs {
            let pt = table(mem, va)?;
            for slot in &mut mem.frame_mut(pt)?[slots] {
                *slot = change(*slot);
            }
        }
        Some(())
    }

    /// Translate `virt` to its physical frame base + entry flags.
    pub fn translate(&self, mem: &dyn FrameMemory, virt: Virt) -> Option<(Phys, u64)> {
        let mut frame = self.pml4_frame;
        for level in 0..4 {
            let table = mem.frame(frame)?;
            let entry = table[index_at(virt, level)];
            if entry & PRESENT == 0 {
                return None;
            }
            if level == 2 && entry & HUGE != 0 {
                // 2 MiB huge page: address is 2 MiB aligned.
                return Some((Phys(entry & HUGE_ADDR_MASK), entry & FLAGS_MASK));
            }
            let next = entry & ADDR_MASK;
            if level == 3 {
                return Some((Phys(next), entry & FLAGS_MASK));
            }
            frame = next;
        }
        None
    }

    /// Map a whole 2 MiB huge page: `virt`/`phys` must be 2 MiB aligned.
    ///
    /// The PD entry is created with `flags | PRESENT | HUGE`; no PT is
    /// allocated for this region.
    pub fn map_2mib(
        &mut self,
        mem: &mut dyn FrameMemory,
        virt: Virt,
        phys: Phys,
        flags: u64,
    ) -> Result<(), MapError> {
        if virt.0 % PAGE_SIZE_2M != 0 || phys.0 % PAGE_SIZE_2M != 0 {
            // Misalignment is a caller bug: reject instead of corrupting
            // the table.
            return Err(MapError::AlreadyMapped);
        }
        let mut frame = self.pml4_frame;
        for level in 0..2 {
            let existing = {
                let table = mem.frame(frame).ok_or(MapError::FrameExhausted)?;
                table[index_at(virt, level)]
            };
            let next = if existing & PRESENT == 0 {
                let fresh = mem.alloc_frame().ok_or(MapError::FrameExhausted)?;
                let table = mem.frame_mut(frame).ok_or(MapError::FrameExhausted)?;
                table[index_at(virt, level)] = fresh | PRESENT | WRITABLE | USER;
                fresh
            } else {
                existing & ADDR_MASK
            };
            frame = next;
        }
        let table = mem.frame_mut(frame).ok_or(MapError::FrameExhausted)?;
        let slot = &mut table[index_at(virt, 2)];
        if *slot & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        *slot = phys.0 | flags | PRESENT | HUGE;
        Ok(())
    }

    /// Identity-map `[start, end)` in 2 MiB huge pages (`end` exclusive).
    ///
    /// Returns the number of huge pages mapped; already-present entries
    /// are skipped (useful when rebuilding the firmware map incrementally).
    pub fn map_identity_2mib(
        &mut self,
        mem: &mut dyn FrameMemory,
        start: u64,
        end: u64,
        flags: u64,
    ) -> Result<usize, MapError> {
        let mut mapped = 0usize;
        let mut at = start;
        while at < end {
            match self.map_2mib(mem, Virt(at), Phys(at), flags) {
                Ok(()) => mapped += 1,
                Err(MapError::AlreadyMapped) => {}
                Err(other) => return Err(other),
            }
            at += PAGE_SIZE_2M;
        }
        Ok(mapped)
    }

    /// Unmap `virt` (clears the leaf entry). Returns the old physical
    /// frame base.
    pub fn unmap_page(&mut self, mem: &mut dyn FrameMemory, virt: Virt) -> Result<Phys, MapError> {
        let mut frame = self.pml4_frame;
        for level in 0..3 {
            let table = mem.frame_mut(frame).ok_or(MapError::NotMapped)?;
            let entry = table[index_at(virt, level)];
            if entry & PRESENT == 0 {
                return Err(MapError::NotMapped);
            }
            if level == 2 && entry & HUGE != 0 {
                let phys = Phys(entry & HUGE_ADDR_MASK);
                table[index_at(virt, 2)] = 0;
                return Ok(phys);
            }
            frame = entry & ADDR_MASK;
        }
        let table = mem.frame_mut(frame).ok_or(MapError::NotMapped)?;
        let slot = &mut table[index_at(virt, 3)];
        if *slot & PRESENT == 0 {
            return Err(MapError::NotMapped);
        }
        let phys = Phys(*slot & ADDR_MASK);
        *slot = 0;
        Ok(phys)
    }
}

/// Address of the page containing `virt`.
pub const fn page_of(virt: Virt) -> u64 {
    virt.0 & !(PAGE_SIZE as u64 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    mod restrictions;
    mod sdk_image;

    /// In-memory frame store: frame 0..N, zero-initialized.
    struct RamFrames {
        frames: Vec<[u64; ENTRIES]>,
        next: u64,
    }

    impl RamFrames {
        fn new(count: u64) -> Self {
            Self {
                frames: vec![[0; ENTRIES]; count as usize],
                next: 0,
            }
        }
    }

    impl FrameMemory for RamFrames {
        fn alloc_frame(&mut self) -> Option<u64> {
            if self.next < self.frames.len() as u64 {
                let f = self.next;
                self.next += 1;
                self.frames[f as usize] = [0; ENTRIES];
                Some(f * PAGE_SIZE as u64)
            } else {
                None
            }
        }

        fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
            let index = (frame / PAGE_SIZE as u64) as usize;
            self.frames.get_mut(index)
        }

        fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
            let index = (frame / PAGE_SIZE as u64) as usize;
            self.frames.get(index)
        }
    }

    fn cow_fixture(frames: u64) -> (RamFrames, cow::CowRegion, u64) {
        let mut mem = RamFrames::new(frames);
        let root = mem.alloc_frame().unwrap();
        let mut mapper = PageTableMapper::new(root);
        let layout = UserSpaceLayout { base: 0x1000_0000, size: PAGE_SIZE_2M };
        for va in (layout.base..layout.base + layout.size).step_by(PAGE_SIZE) {
            mapper.map_page(&mut mem, Virt(va), Phys(va), WRITABLE | USER | NO_EXEC).unwrap();
        }
        (mem, cow::CowRegion::new(layout).unwrap(), root)
    }

    #[test]
    fn foreign_root_hides_the_sdk_window_until_root_release() {
        let (mut mem, mut cow, root) = cow_fixture(12);
        let mapper = PageTableMapper::new(root);
        let start = 0x1000_0000;
        let page = PAGE_SIZE as u64;
        let flags = |m: &RamFrames, at| mapper.translate(m, Virt(at)).unwrap().1;
        assert!(mapper.hide_user_pages(&mut mem, Virt(start), PAGE_SIZE_2M + page).is_none());
        assert_ne!(flags(&mem, start) & USER, 0);
        mapper.hide_user_pages(&mut mem, Virt(start), PAGE_SIZE_2M).unwrap();
        for at in [start, start + PAGE_SIZE_2M - page] {
            assert_eq!(flags(&mem, at) & (PRESENT | USER | WRITABLE), PRESENT | WRITABLE);
            assert_eq!(mapper.translate(&mem, Virt(at)).unwrap().0, Phys(at));
        }
        assert!(mapper.deny_execute(&mut mem, Virt(start), page).is_none());
        cow.release(&mut mem, root, |_| panic!());
        assert_ne!(flags(&mem, start) & USER, 0);
    }

    #[test]
    fn direct_roots_allocate_only_tables_and_never_own_the_sdk_window() {
        let (mut mem, mut cow, source) = cow_fixture(12);
        let layout = UserSpaceLayout { base: 0x1000_0000, size: PAGE_SIZE_2M };
        let before = mem.next;
        let child = map_direct_user_space(&mut mem, source, layout).unwrap();
        assert_eq!(mem.next - before, 4);
        let mapper = PageTableMapper::new(child);
        let parent = PageTableMapper::new(source);
        let start = Virt(layout.base);
        mapper.hide_user_pages(&mut mem, start, layout.size).unwrap();
        assert!(mapper.deny_execute(&mut mem, start, layout.size).is_none());
        for at in (layout.base..layout.base + layout.size).step_by(PAGE_SIZE) {
            let (phys, flags) = mapper.translate(&mem, Virt(at)).unwrap();
            assert_eq!(phys, Phys(at));
            assert_eq!(flags & (PRESENT | USER | WRITABLE), PRESENT | WRITABLE);
            assert_ne!(parent.translate(&mem, Virt(at)).unwrap().1 & USER, 0);
        }
        cow.release(&mut mem, child, |_| panic!("no data frames to reclaim"));
        assert_ne!(parent.translate(&mem, start).unwrap().1 & NO_EXEC, 0);
        assert_eq!(mapper.translate(&mem, start).unwrap().1 & NO_EXEC, 0);
    }

    struct Counted(RamFrames, core::cell::Cell<usize>, usize);
    impl FrameMemory for Counted {
        fn alloc_frame(&mut self) -> Option<u64> {
            self.0.alloc_frame()
        }
        fn frame(&self, address: u64) -> Option<&[u64; ENTRIES]> {
            self.1.set(self.1.get() + 1);
            self.0.frame(address)
        }
        fn frame_mut(&mut self, address: u64) -> Option<&mut [u64; ENTRIES]> {
            self.2 += 1;
            self.0.frame_mut(address)
        }
    }

    #[test]
    fn direct_sixteen_mib_reservation_batches_borrows_and_filters_inherited_roots() {
        use core::cell::Cell;

        let (mut mem, _, source) = cow_fixture(32);
        let sparse_at = sparse::BASE;
        let slot = (sparse_at >> 39) as usize;
        let fresh = core::array::from_fn::<_, 4, _>(|_| mem.alloc_frame().unwrap());
        sparse::commit(&mut mem, source, sparse_at, PAGE_SIZE as u64, 1, &fresh).unwrap();
        mem.frame_mut(source).unwrap()[arena::SLOT] = fresh[0] | PRESENT | WRITABLE | USER;
        for i in [31, 32, 63, 64, 510, 511] {
            if i != slot && i != arena::SLOT {
                mem.frame_mut(source).unwrap()[i] = (i as u64 * 4096) | PRESENT;
            }
        }
        let original = *mem.frame(source).unwrap();
        let before = mem.next;
        let mut counted = Counted(mem, Cell::new(0), 0);
        let layout = UserSpaceLayout { base: 0x1000_0000, size: 8 * PAGE_SIZE_2M };
        let child = map_direct_user_space(&mut counted, source, layout).unwrap();
        assert_eq!(counted.0.next - before, 11);
        assert!(counted.1.get() <= 50);
        assert!(counted.2 <= 64);
        let mem = counted.0;
        assert_eq!(mem.frame(source).unwrap(), &original);
        let root = mem.frame(child).unwrap();
        assert_eq!(root[slot], 0);
        assert_eq!(root[arena::SLOT], 0);
        for i in 1..ENTRIES {
            if i != slot && i != arena::SLOT {
                assert_eq!(root[i], original[i]);
            }
        }
        let map = PageTableMapper::new(child);
        for at in (layout.base..layout.base + layout.size).step_by(PAGE_SIZE) {
            let (phys, flags) = map.translate(&mem, Virt(at)).unwrap();
            assert_eq!(phys, Phys(at));
            assert_eq!(flags & (PRESENT | USER | WRITABLE), PRESENT | WRITABLE);
        }
    }

    #[test]
    fn direct_reservation_rejects_partial_or_out_of_range_tables_before_allocation() {
        let (mut mem, _, source) = cow_fixture(12);
        let before = mem.next;
        for (base, size) in [(0, PAGE_SIZE_2M), (PAGE_SIZE_2M, PAGE_SIZE as u64),
                             (1 << 30, PAGE_SIZE_2M), (u64::MAX, PAGE_SIZE_2M)] {
            assert!(map_direct_user_space(&mut mem, source, UserSpaceLayout { base, size }).is_none());
        }
        assert_eq!(before, mem.next);
        let (mut small, _, source) = cow_fixture(7);
        let layout = UserSpaceLayout { base: 0x1000_0000, size: PAGE_SIZE_2M };
        assert!(map_direct_user_space(&mut small, source, layout).is_none());
        assert_ne!(PageTableMapper::new(source).translate(&small, Virt(layout.base)).unwrap().1 & USER, 0);
    }

    #[test]
    fn nx_preserves_data_and_neighbors_and_rejects_large_or_missing_pages() {
        let mut mem = RamFrames::new(12);
        let root = mem.alloc_frame().unwrap();
        let mut mapper = PageTableMapper::new(root);
        let p = PAGE_SIZE as u64;
        for i in 1..=3 {
            mapper.map_page(&mut mem, Virt(i * p), Phys(i * p), USER | WRITABLE).unwrap();
        }
        mapper.map_2mib(&mut mem, Virt(PAGE_SIZE_2M), Phys(PAGE_SIZE_2M), USER).unwrap();
        for (addr, len) in [(0,p), (p,0), (p+1,p), (p,p+1), (p,4*p), (PAGE_SIZE_2M,p),
            ((1 << 47) + p,p), (u64::MAX - p + 1,p)] {
            assert!(mapper.deny_execute(&mut mem, Virt(addr), len).is_none());
        }
        mapper.deny_execute(&mut mem, Virt(p), 2*p).unwrap();
        for i in 1..=3 {
            let (phys, flags) = mapper.translate(&mem, Virt(i * p)).unwrap();
            assert_eq!(phys, Phys(i * p));
            assert_eq!(flags & (USER | WRITABLE), USER | WRITABLE);
            assert_eq!(flags & NO_EXEC != 0, i < 3);
        }
    }

    #[test]
    fn fresh_roots_exclude_the_private_arena_for_launch_and_fork() {
        let (mut mem, mut cow, source) = cow_fixture(24);
        let frames: Vec<_> = (0..arena::footprint(1).unwrap())
            .map(|_| mem.alloc_frame().unwrap()).collect();
        arena::publish(&mut mem, source, 0, 1, &frames).unwrap();
        let layout = UserSpaceLayout { base: 0x1000_0000, size: PAGE_SIZE_2M };
        let launched = map_private_user_space(&mut mem, source, layout,
            |_, addr| Some(addr + 0x200_0000)).unwrap();
        let forked = cow.fork(&mut mem, source).unwrap();
        for child in [launched, forked] {
            assert_eq!(mem.frame(child).unwrap()[arena::SLOT], 0);
            assert!(!arena::contains(&mem, child, arena::BASE, 1));
        }
        let own: Vec<_> = (0..arena::footprint(1).unwrap())
            .map(|_| mem.alloc_frame().unwrap()).collect();
        arena::publish(&mut mem, forked, 0, 1, &own).unwrap();
        assert!(arena::contains(&mem, source, arena::BASE, 1));
        let page = |root| PageTableMapper::new(root).translate(&mem, Virt(arena::BASE)).unwrap().0;
        assert_ne!(page(source), page(forked));
        assert!(!arena::contains(&mem, launched, arena::BASE, 1));
    }

    #[test]
    fn desktop_roots_have_distinct_leaves_and_independent_teardown() {
        let (mut mem, mut cow, source) = cow_fixture(12);
        let va = 0x1000_0000;
        let layout = UserSpaceLayout { base: va, size: PAGE_SIZE_2M };
        let first = map_private_user_space(&mut mem, source, layout, |_, addr| Some(addr + 0x200_0000)).unwrap();
        let second = map_private_user_space(&mut mem, source, layout, |_, addr| Some(addr + 0x400_0000)).unwrap();
        let translate = |root, m: &RamFrames| PageTableMapper::new(root).translate(m, Virt(va)).unwrap().0;
        assert_eq!(translate(first, &mem), Phys(0x1200_0000));
        let mut freed = Vec::new();
        cow.release(&mut mem, first, |frame| freed.push(frame));
        assert_eq!(freed.len(), ENTRIES);
        assert_eq!(translate(source, &mem), Phys(va));
        assert_eq!(translate(second, &mem), Phys(0x1400_0000));
    }

    #[test]
    fn partial_desktop_map_does_not_modify_template() {
        let (mut mem, _, source) = cow_fixture(8);
        let base = 0x1000_0000;
        let layout = UserSpaceLayout { base, size: PAGE_SIZE_2M };
        assert!(map_private_user_space(&mut mem, source, layout, |_, addr| (addr == base).then_some(0x6000_0000)).is_none());
        assert_eq!(PageTableMapper::new(source).translate(&mem, Virt(base)).unwrap().0, Phys(base));
    }

    #[test]
    fn cow_fork_allocates_only_tables_and_copies_once_per_writer() {
        use cow::Resolution::*;
        let (mut mem, mut region, root) = cow_fixture(12);
        let va = 0x1000_0000;
        let before = mem.next;
        let child = region.fork(&mut mem, root).unwrap();
        assert_eq!(mem.next - before, 4);
        assert_eq!(region.required_capacity(true), 2 * ENTRIES + 4);
        for space in [root, child] {
            let (phys, flags) = PageTableMapper::new(space).translate(&mem, Virt(va)).unwrap();
            assert_eq!(phys, Phys(va));
            assert_eq!(flags & (WRITABLE | NO_EXEC), NO_EXEC);
        }
        let private = 0x9000_0000;
        assert_eq!(region.resolve(&mut mem, child, va + 4095, 7, |addr| {
            assert_eq!(addr, va);
            Some(private)
        }), Some(Copied));
        assert_eq!(region.resolve(&mut mem, child, va, 7, |_| panic!()), None);
        assert_eq!(region.resolve(&mut mem, root, va, 3, |_| panic!()), Some(Promoted));
        assert_eq!(region.pending_copies(), ENTRIES - 1);
        let grandchild = region.fork(&mut mem, child).unwrap();
        assert_eq!(region.resolve(&mut mem, child, va, 3, |_| Some(private + 4096)), Some(Copied));
        assert_eq!(PageTableMapper::new(grandchild).translate(&mem, Virt(va)).unwrap().0, Phys(private));
        let mut freed = Vec::new();
        for space in [child, root, grandchild] {
            region.release(&mut mem, space, |frame| freed.push(frame));
        }
        assert_eq!(freed, [private + 4096, private]);
        assert_eq!(region.pending_copies(), 0);
        assert_eq!(PageTableMapper::new(root).translate(&mem, Virt(va)).unwrap().0, Phys(va));
    }

    #[test]
    fn cow_rejects_other_faults_and_failed_copy_keeps_sharing() {
        let (mut mem, mut region, root) = cow_fixture(8);
        let va = 0x1000_0000;
        let child = region.fork(&mut mem, root).unwrap();
        for (addr, error) in [(va, 0), (va, 6), (va, 5), (va, 15), (va - 1, 7), (va + PAGE_SIZE_2M, 7)] {
            assert_eq!(region.resolve(&mut mem, child, addr, error, |_| panic!()), None);
        }
        assert_eq!(region.resolve(&mut mem, child, va, 7, |_| None), None);
        assert_eq!(region.resolve(&mut mem, root, va, 7, |_| Some(0x8000)), Some(cow::Resolution::Copied));
        region.release(&mut mem, child, |_| panic!());
        assert_eq!(region.resolve(&mut mem, root, va + 4096, 7, |_| panic!()), Some(cow::Resolution::Promoted));
    }

    #[test]
    fn cow_table_exhaustion_leaves_parent_writable() {
        let (mut mem, mut region, root) = cow_fixture(7);
        assert_eq!(region.fork(&mut mem, root), None);
        let (_, flags) = PageTableMapper::new(root).translate(&mem, Virt(0x1000_0000)).unwrap();
        assert_ne!(flags & WRITABLE, 0);
        region.release(&mut mem, root, |_| panic!());
    }

    #[test]
    fn cow_exec_zero_aliases_survive_fork_and_free_exactly_once() {
        let (mut mem, mut region, root) = cow_fixture(8);
        let va = 0x1000_0000;
        let zero = 0x8000_0000;
        region.reset_zeroed(&mut mem, root, zero, |_| panic!());
        let child = region.fork(&mut mem, root).unwrap();
        let mut freed = Vec::new();
        region.release(&mut mem, root, |frame| freed.push(frame));
        assert!(freed.is_empty());
        assert_eq!(region.resolve(&mut mem, child, va, 3, |_| Some(zero + 4096)), Some(cow::Resolution::Copied));
        let mapper = PageTableMapper::new(child);
        assert_eq!(mapper.translate(&mem, Virt(va + 4096)).unwrap().0, Phys(zero));
        region.release(&mut mem, child, |frame| freed.push(frame));
        assert_eq!(freed, [zero + 4096, zero]);
    }

    struct FlatMemory {
        base: u64,
        bytes: Vec<u8>,
    }

    impl AppMemory for FlatMemory {
        fn read(&self, virt: u64, out: &mut [u8]) -> bool {
            let Some(offset) = virt.checked_sub(self.base) else { return false };
            let start = offset as usize;
            if start + out.len() > self.bytes.len() {
                return false;
            }
            out.copy_from_slice(&self.bytes[start..start + out.len()]);
            true
        }
    }

    #[test]
    fn clones_app_region_into_private_frames() {
        let base = 0x1000_0000u64;
        let size = 3 * PAGE_SIZE as u64;
        let mut ram = RamFrames::new(64);
        let pml4 = ram.alloc_frame().unwrap();
        let pdpt = ram.alloc_frame().unwrap();
        let pd = ram.alloc_frame().unwrap();
        ram.frame_mut(pml4).unwrap()[0] = pdpt | PRESENT | WRITABLE | USER;
        ram.frame_mut(pdpt).unwrap()[0] = pd | PRESENT | WRITABLE | USER;
        let index = (base / PAGE_SIZE_2M) as usize;
        ram.frame_mut(pd).unwrap()[index] =
            (base - base % PAGE_SIZE_2M) | PRESENT | WRITABLE | USER | HUGE;
        ram.frame_mut(pd).unwrap()[1] = 0x40_0000 | PRESENT | WRITABLE | USER | HUGE;

        let mut bytes = vec![0u8; size as usize];
        for (offset, byte) in bytes.iter_mut().enumerate() {
            *byte = (offset % 251) as u8;
        }
        let flat = FlatMemory { base, bytes };
        let layout = UserSpaceLayout { base, size };
        let clone = clone_user_address_space(&mut ram, pml4, layout, &flat).unwrap();
        assert_ne!(clone, pml4);
        let clone_pml4 = ram.frame(clone).unwrap();
        assert_ne!(clone_pml4[0] & ADDR_MASK, pdpt);
        let clone_pdpt = clone_pml4[0] & ADDR_MASK;
        assert_ne!(ram.frame(clone_pdpt).unwrap()[0] & ADDR_MASK, pd);
        let clone_pd = ram.frame(clone_pdpt).unwrap()[0] & ADDR_MASK;
        assert_eq!(
            ram.frame(clone_pd).unwrap()[1] & HUGE_ADDR_MASK,
            0x40_0000
        );

        let mapper = PageTableMapper::new(clone);
        for page in 0..(size / PAGE_SIZE as u64) {
            let virt = base + page * PAGE_SIZE as u64;
            let (phys, flags) = mapper.translate(&ram, Virt(virt)).unwrap();
            assert_eq!(flags & (PRESENT | WRITABLE | USER), PRESENT | WRITABLE | USER);
            let copied = unsafe {
                core::slice::from_raw_parts(
                    ram.frame(phys.0).unwrap().as_ptr() as *const u8,
                    PAGE_SIZE,
                )
            };
            let expected = flat.read(virt, &mut [0u8; PAGE_SIZE]);
            assert!(expected);
            let mut want = [0u8; PAGE_SIZE];
            flat.read(virt, &mut want);
            assert_eq!(copied, &want[..]);
        }

        let mut changed = flat;
        changed.bytes[0] ^= 0xff;
        let (first_phys, _) = mapper.translate(&ram, Virt(base)).unwrap();
        let first = unsafe {
            core::slice::from_raw_parts(
                ram.frame(first_phys.0).unwrap().as_ptr() as *const u8,
                PAGE_SIZE,
            )
        };
        assert_eq!(first[0], 0);
    }

    #[test]
    fn rejects_unaligned_clone_layout() {
        let mut ram = RamFrames::new(8);
        let pml4 = ram.alloc_frame().unwrap();
        let flat = FlatMemory { base: 0x1000_0000, bytes: vec![0u8; PAGE_SIZE] };
        assert!(clone_user_address_space(
            &mut ram,
            pml4,
            UserSpaceLayout { base: 0x1000_1000, size: PAGE_SIZE as u64 },
            &flat,
        )
        .is_none());
    }

    #[test]
    fn map_and_translate_roundtrip() {
        let mut ram = RamFrames::new(64);
        let pml4 = ram.alloc_frame().unwrap();
        let mut mapper = PageTableMapper::new(pml4);
        mapper
            .map_page(&mut ram, Virt(0x0040_0000), Phys(0x5000), WRITABLE | USER)
            .expect("map");
        let (phys, flags) = mapper.translate(&ram, Virt(0x0040_0002)).expect("translate");
        assert_eq!(phys, Phys(0x5000));
        assert_eq!(flags & WRITABLE, WRITABLE);
        assert_eq!(flags & USER, USER);
    }

    #[test]
    fn remapping_rejected() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        mapper.map_page(&mut ram, Virt(0x1000), Phys(0x2000), 0).unwrap();
        assert_eq!(
            mapper.map_page(&mut ram, Virt(0x1000), Phys(0x3000), 0),
            Err(MapError::AlreadyMapped)
        );
    }

    #[test]
    fn unmap_then_translate_is_none() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        mapper.map_page(&mut ram, Virt(0x2000), Phys(0x9000), 0).unwrap();
        let removed = mapper.unmap_page(&mut ram, Virt(0x2000)).expect("unmap");
        assert_eq!(removed, Phys(0x9000));
        assert!(mapper.translate(&ram, Virt(0x2000)).is_none());
        assert_eq!(mapper.unmap_page(&mut ram, Virt(0x2000)), Err(MapError::NotMapped));
    }

    #[test]
    fn unmapped_translate_is_none() {
        let ram = RamFrames::new(64);
        let mapper = PageTableMapper::new(0);
        assert!(mapper.translate(&ram, Virt(0x0040_0000)).is_none());
    }

    #[test]
    fn tables_created_lazily_and_shared() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        // Two pages in the same 2MiB region share PD/PT path tables.
        mapper.map_page(&mut ram, Virt(0x0040_0000), Phys(0x1_0000), 0).unwrap();
        let used_after_first = ram.next;
        assert!(used_after_first >= 4, "PML4+PDPT+PD+PT created");
        mapper.map_page(&mut ram, Virt(0x0040_1000), Phys(0x1_1000), 0).unwrap();
        assert_eq!(ram.next, used_after_first, "no new tables for the same region");
    }

    #[test]
    fn full_pt_boundary() {
        let mut ram = RamFrames::new(2048);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        // Fill 512 pages (one whole PT) — all must map and translate back.
        for i in 0..ENTRIES as u64 {
            let virt = Virt(0x0040_0000 + i * PAGE_SIZE as u64);
            mapper.map_page(&mut ram, virt, Phys(i * 0x1000 + 0x10_0000), WRITABLE).unwrap();
        }
        let (phys, _) = mapper.translate(&ram, Virt(0x0040_0000 + 511 * 0x1000)).unwrap();
        assert_eq!(phys, Phys(511 * 0x1000 + 0x10_0000));
    }

    #[test]
    fn huge_page_map_translate_unmap() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        mapper
            .map_2mib(&mut ram, Virt(0x4000_0000), Phys(0x4000_0000), WRITABLE | NO_EXEC)
            .expect("map 2MiB");
        // Any offset inside the huge page translates to its base.
        let (phys, flags) = mapper.translate(&ram, Virt(0x4000_1234)).expect("translate");
        assert_eq!(phys, Phys(0x4000_0000));
        assert_ne!(flags & NO_EXEC, 0);
        let removed = mapper.unmap_page(&mut ram, Virt(0x4001_2345)).expect("unmap huge");
        assert_eq!(removed, Phys(0x4000_0000));
        assert!(mapper.translate(&ram, Virt(0x4000_0000)).is_none());
    }

    #[test]
    fn huge_page_misalignment_rejected() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        assert!(mapper.map_2mib(&mut ram, Virt(0x1000), Phys(0x0), 0).is_err());
        assert!(mapper.map_2mib(&mut ram, Virt(0x0), Phys(0x1000), 0).is_err());
    }

    #[test]
    fn huge_and_4k_conflict_detected() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        mapper.map_2mib(&mut ram, Virt(0x4000_0000), Phys(0x4000_0000), 0).unwrap();
        // A 4K map inside the huge region hits the present PD entry path.
        assert!(mapper.map_page(&mut ram, Virt(0x4000_1000), Phys(0x9000), 0).is_err());
    }

    #[test]
    fn identity_region_maps_and_skips_existing() {
        let mut ram = RamFrames::new(4096);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        let mapped = mapper.map_identity_2mib(&mut ram, 0, 16 * PAGE_SIZE_2M, WRITABLE).unwrap();
        assert_eq!(mapped, 16);
        // Re-running skips present entries instead of failing.
        let again = mapper.map_identity_2mib(&mut ram, 0, 16 * PAGE_SIZE_2M, WRITABLE).unwrap();
        assert_eq!(again, 0);
        let (phys, _) = mapper.translate(&ram, Virt(5 * PAGE_SIZE_2M + 0x777)).unwrap();
        assert_eq!(phys, Phys(5 * PAGE_SIZE_2M));
    }

    #[test]
    fn page_of_aligns_down() {
        assert_eq!(page_of(Virt(0x1234)), 0x1000);
        assert_eq!(page_of(Virt(0xFFFF_F000_0000_0FFF)), 0xFFFF_F000_0000_0000);
    }
}
