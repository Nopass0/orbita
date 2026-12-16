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

mod active_root;
mod alias;
mod mtrr;
mod pat;
pub use mtrr::{mtrr_coverage, mtrr_default, MtrrCoverage, MtrrCoverageError, mtrr_variable, MtrrDecodeError, MtrrDefault, MtrrType, MtrrVariable, MtrrVariableError};
pub use pat::{pat_entry, PatDecodeError, PatMemoryType};
pub use active_root::ActiveRootError;

pub use alias::{
    low_kernel_aliases, AliasWindowError, AliasWindowObservation, LOW_ALIAS_HIGH_BASE,
    LOW_ALIAS_PHYSICAL_END, MAX_ALIAS_PAGES,
};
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

/// Read-only interpretation of a 4 KiB or 2 MiB mapping in four-level paging.
///
/// This is derived from the supplied page tables, not from the CPU's TLB or
/// its control registers. It does not prove the final memory type or the
/// absence of other mappings to the physical page.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct MappingObservation {
    /// Physical address including the offset within the leaf.
    pub physical: Phys,
    /// Size of the decoded leaf in bytes.
    pub page_bytes: u64,
    /// All paging levels permit user access.
    pub user: bool,
    /// All paging levels set R/W. Supervisor behavior also depends on CR0.WP.
    pub writable: bool,
    /// At least one paging level sets XD. Interpretation depends on EFER.NXE.
    pub execute_disabled: bool,
    /// Leaf PAT selector (PAT, PCD, PWT), not an effective memory type.
    pub pat_index: u8,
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

    // Copy entry by entry: the kernel syscall stack is only 16 KiB, so whole
    // 4 KiB tables must never be held in locals.
    for index in 0..ENTRIES {
        let value = memory.frame(source_pml4)?[index];
        memory.frame_mut(new_pml4)?[index] = value;
    }
    memory.frame_mut(new_pml4)?[0] = new_pdpt | PRESENT | WRITABLE | USER;
    for index in 0..ENTRIES {
        let value = memory.frame(source_pdpt)?[index];
        memory.frame_mut(new_pdpt)?[index] = value;
    }
    memory.frame_mut(new_pdpt)?[0] = new_pd | PRESENT | WRITABLE | USER;
    for index in 0..ENTRIES {
        let value = memory.frame(source_pd)?[index];
        memory.frame_mut(new_pd)?[index] = value;
    }

    Some((new_pml4, new_pd))
}

/// Copy-on-write mappings for the low application region.
pub mod cow;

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
        let mut virt = copy_start;
        while virt < copy_end {
            let frame = memory.alloc_frame()?;
            let destination = memory.frame_mut(frame)?;
            // SAFETY: one frame is exactly PAGE_SIZE bytes; the cast keeps the
            // borrow for the duration of the copy.
            let bytes = unsafe {
                core::slice::from_raw_parts_mut(
                    destination.as_mut_ptr() as *mut u8,
                    PAGE_SIZE,
                )
            };
            if !source.read(virt, bytes) {
                return None;
            }
            let table_entry = ((virt - region_start) / PAGE_SIZE as u64) as usize;
            memory.frame_mut(table)?[table_entry] =
                frame | PRESENT | WRITABLE | USER;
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

    /// Observe `virt` without creating, replacing or dereferencing a mapping.
    ///
    /// Reads at most four entries from `mem`. Returns `None` for unmapped,
    /// noncanonical or unsupported virtual addresses (including 1 GiB leaves).
    /// Use this for diagnostics; PAT/MTRR, CR0.WP, EFER.NXE, stale TLB entries
    /// and aliases are outside its model. Unlike [Self::translate], this
    /// reports inherited permission bits and the full physical byte address.
    pub fn observe_mapping(&self, mem: &dyn FrameMemory, virt: Virt) -> Option<MappingObservation> {
        if (((virt.0 as i64) << 16) >> 16) as u64 != virt.0 {
            return None;
        }
        const TYPE_BITS: u64 = (1 << 3) | (1 << 4);
        const HUGE_PAT: u64 = 1 << 12;
        const HUGE_RESERVED: u64 = 0x1f_e000;

        let mut frame = self.pml4_frame;
        let (mut user, mut writable, mut execute_disabled) = (true, true, false);
        for level in 0..4 {
            let entry = mem.frame(frame)?[index_at(virt, level)];
            if entry & PRESENT == 0 || (level < 2 && entry & HUGE != 0) {
                return None;
            }
            user &= entry & USER != 0;
            writable &= entry & WRITABLE != 0;
            execute_disabled |= entry & NO_EXEC != 0;
            let (address_mask, page_bytes, pat_bit) = if level == 2 && entry & HUGE != 0 {
                if entry & HUGE_RESERVED != 0 {
                    return None;
                }
                (HUGE_ADDR_MASK, PAGE_SIZE_2M, HUGE_PAT)
            } else if level == 3 {
                (ADDR_MASK, PAGE_SIZE as u64, HUGE)
            } else {
                frame = entry & ADDR_MASK;
                continue;
            };
            let offset = virt.0 & (page_bytes - 1);
            let low_bits = ((entry & TYPE_BITS) >> 3) as u8;
            return Some(MappingObservation {
                physical: Phys((entry & address_mask) | offset),
                page_bytes,
                user,
                writable,
                execute_disabled,
                pat_index: low_bits | if entry & pat_bit != 0 { 4 } else { 0 },
            });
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
    fn observe_small_mapping_accounts_for_parent_permissions_and_leaf_pat() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        mapper
            .map_page(
                &mut ram,
                Virt(0x4000),
                Phys(0x9000),
                WRITABLE | USER | HUGE | 1 << 3,
            )
            .unwrap();

        let address = Virt(0x4abc);
        let initial = mapper.observe_mapping(&ram, address).unwrap();
        assert_eq!(initial.physical, Phys(0x9abc));
        assert_eq!(initial.page_bytes, 4096);
        assert!(initial.user && initial.writable && !initial.execute_disabled);
        assert_eq!(initial.pat_index, 5);

        let root = &mut ram.frame_mut(mapper.pml4_frame).unwrap()[0];
        *root = (*root & !(USER | WRITABLE)) | NO_EXEC | 1 << 4;
        let restricted = mapper.observe_mapping(&ram, address).unwrap();
        assert_eq!(
            restricted,
            MappingObservation {
                user: false,
                writable: false,
                execute_disabled: true,
                ..initial
            }
        );
        assert_eq!(mapper.translate(&ram, address).unwrap().1 & USER, USER);
    }

    #[test]
    fn observe_huge_mapping_distinguishes_pat_and_rejects_unsupported_entries() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        let address = Virt(0xffff_8000_0060_1234);
        mapper
            .map_2mib(
                &mut ram,
                Virt(address.0 & !(PAGE_SIZE_2M - 1)),
                Phys(0x0040_0000),
                1 << 12 | 1 << 4,
            )
            .unwrap();
        let snapshot = mapper.observe_mapping(&ram, address).unwrap();
        assert_eq!(snapshot.physical, Phys(0x0040_1234));
        assert_eq!(snapshot.page_bytes, PAGE_SIZE_2M);
        assert_eq!(snapshot.pat_index, 6);
        assert!(!snapshot.user && !snapshot.writable);
        assert!(
            mapper
                .observe_mapping(&ram, Virt(0x0000_8000_0060_1234))
                .is_none()
        );

        let parent = ram.frame(mapper.pml4_frame).unwrap()[index_at(address, 0)] & ADDR_MASK;
        let directory = ram.frame(parent).unwrap()[index_at(address, 1)] & ADDR_MASK;
        ram.frame_mut(directory).unwrap()[index_at(address, 2)] |= 1 << 13;
        assert!(mapper.observe_mapping(&ram, address).is_none());
        ram.frame_mut(parent).unwrap()[index_at(address, 1)] |= HUGE;
        assert!(mapper.observe_mapping(&ram, address).is_none());
    }

    #[test]
    fn observes_two_aliases_across_huge_leaf_boundary_and_mixed_leaf_sizes() {
        let mut ram = RamFrames::new(64);
        let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
        let p = 0x3ff000;
        let high = 0xffff_8000_0040_8000;
        let aliases = [Virt(p), Virt(high)];
        for a in [0x20_0000, 0x40_0000] {
            mapper.map_2mib(&mut ram, Virt(a), Phys(a), WRITABLE | NO_EXEC | (1 << 12))
                .unwrap();
        }
        for i in 0..3 {
            let flags = HUGE | if i != 1 { NO_EXEC } else { 0 };
            mapper.map_page(&mut ram, Virt(high + i * 4096), Phys(p + i * 4096), flags)
                .unwrap();
        }
        assert_eq!(
            mapper.observe_supervisor_aliases(&ram, aliases, Phys(p), 3 * 4096),
            Ok(AliasWindowObservation { pat_index: 4, any_writable: [true, false],
                all_execute_disabled: [true, false] })
        );
    }

    #[test]
    fn window_rejects_tail_page_holes_wrong_physical_user_and_different_pat() {
        let p = 0x1fe000;
        let aliases = [Virt(0x400000), Virt(0xffff_8000_0000_8000)];
        for (second_phys, second_flags, expected) in [
            (None, 0, AliasWindowError::NoMapping { alias: 1, page: 1 }),
            (Some(p + 8192), 0, AliasWindowError::WrongPhysical { alias: 1, page: 1 }),
            (Some(p + 4096), USER, AliasWindowError::UserPage { alias: 1, page: 1 }),
            (Some(p + 4096), 1 << 4, AliasWindowError::DifferentPat { alias: 1, page: 1 }),
        ] {
            let mut ram = RamFrames::new(64);
            let mut mapper = PageTableMapper::new(ram.alloc_frame().unwrap());
            for alias in aliases {
                mapper.map_page(&mut ram, alias, Phys(p), NO_EXEC).unwrap();
            }
            mapper.map_page(&mut ram, Virt(aliases[0].0 + 4096), Phys(p + 4096), 0).unwrap();
            if let Some(addr) = second_phys {
                mapper.map_page(&mut ram, Virt(aliases[1].0 + 4096), Phys(addr), second_flags).unwrap();
            }
            assert_eq!(mapper.observe_supervisor_aliases(&ram, aliases, Phys(p), 8192), Err(expected));
        }
    }

    #[test]
    fn window_rejects_invalid_shapes_before_reading_frames() {
        let ram = RamFrames::new(0);
        let mapper = PageTableMapper::new(0);
        for (aliases, physical, len) in [
            ([Virt(0x2000), Virt(0x10000)], Phys(0x2000), 0),
            ([Virt(0x2000), Virt(0x10000)], Phys(0x2000), 65536 + 4096),
            ([Virt(0x2000), Virt(0x10000)], Phys(0x2000), 8191),
            ([Virt(0x2000), Virt(0x10001)], Phys(0x2000), 8192),
            ([Virt(0x2000), Virt(0x10000)], Phys(0x2001), 8192),
            ([Virt(0x2000), Virt(0x3000)], Phys(0x2000), 8192),
            ([Virt(0x2000), Virt(0xffff_ffff_ffff_f000)], Phys(0x2000), 8192),
            ([Virt(0x2000), Virt(0x10000)], Phys(0xffff_ffff_ffff_f000), 8192),
        ] {
            assert_eq!(mapper.observe_supervisor_aliases(&ram, aliases, physical, len),
                Err(AliasWindowError::Shape));
        }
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
