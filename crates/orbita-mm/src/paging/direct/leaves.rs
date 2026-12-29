//! Install the authenticated reader in a vacant high slot. The private
//! root shares no user frame, page table or data with the source image.
use super::{
    ADDR_MASK, DirectRoot, ENTRIES, FrameMemory, PAGE_SIZE, PERSISTENT_FRAMES, Pool, give_back,
};
use crate::paging::sparse;

const SLOT: usize = sparse::SLOTS.start;
const STACK_DIR: usize = 8;
const STACK_LEAF: usize = ENTRIES - 2;
const _: () = assert!(PAGE_SIZE == 4096 && ENTRIES == 512 && SLOT << 39 == sparse::BASE as usize);

impl DirectRoot {
    /// Two ancestors, one PT for RX and a separate PT for the guarded stack.
    pub const READER_TABLES: usize = 4;
    /// Four private tables, one code page and two stack pages.
    pub const READER_FRAMES: usize = Self::READER_TABLES + 3;
    /// The private stack ends at the next 2 MiB boundary in the same PD.
    pub const READER_TOP: u64 = sparse::BASE + (((STACK_DIR + 1) as u64) << 21);

    /// The caller must own a stopped direct root, account for all seven
    /// frames and flush its translations after success. EFER.NXE must be
    /// active. On failure no new link or allocated frame survives.
    pub fn install_reader(
        &self,
        mem: &mut dyn FrameMemory,
        scratch: &mut [u64],
        text: &[u8],
        stack: &[u8],
        still_owned: impl FnOnce() -> bool,
    ) -> Option<()> {
        self.reader_with(&PERSISTENT_FRAMES, mem, scratch, text, stack, still_owned)
    }

    pub(super) fn reader_with(
        &self,
        frames: &Pool,
        mem: &mut dyn FrameMemory,
        scratch: &mut [u64],
        text: &[u8],
        stack: &[u8],
        still_owned: impl FnOnce() -> bool,
    ) -> Option<()> {
        // The existing reader reserves 5120 bytes below the initial stack.
        // This bounds the suffix to a single page, including any alignment.
        let slots: &mut [u64; Self::READER_FRAMES] = scratch.try_into().ok()?;
        if !(1..=PAGE_SIZE).contains(&text.len())
            || !(1..=2 * PAGE_SIZE - 5120).contains(&stack.len())
            || !stack.len().is_multiple_of(16)
            || !self.validate(mem)
            || mem.frame(self.address())?[SLOT] != 0
        {
            return None;
        }

        // Never hold the allocator across a FrameMemory access or callback.
        // A single allocation zeroes the entire issued prefix, even on a
        // short allocation. Until publication every frame is disposable.
        let count = frames.lock().as_mut()?.allocate_batch(slots);
        if count != slots.len()
            || self
                .fill_reader(mem, slots, text, stack, still_owned)
                .is_none()
        {
            give_back(
                frames.lock().as_mut().expect("installed persistent pool"),
                &slots[..count],
            );
            return None;
        }
        Some(())
    }

    fn fill_reader(
        &self,
        mem: &mut dyn FrameMemory,
        slots: &[u64; Self::READER_FRAMES],
        text: &[u8],
        stack: &[u8],
        still_owned: impl FnOnce() -> bool,
    ) -> Option<()> {
        let app = self.layout.base..self.layout.base + self.layout.size;
        for (i, &f) in slots.iter().enumerate() {
            if f == 0
                || f & !ADDR_MASK != 0
                || app.contains(&f)
                || self.tables.contains(&f)
                || slots[..i].contains(&f)
            {
                return None;
            }
            mem.frame(f)?;
        }
        let &[pdpt, pd, code_pt, stack_pt, rx, low, high] = slots;
        let code_flags = sparse::Protection::isolated(5).flags()?;
        let stack_flags = sparse::Protection::isolated(3).flags()?;
        bytes(mem.frame_mut(rx)?)[..text.len()].copy_from_slice(text);
        bytes(mem.frame_mut(high)?)[PAGE_SIZE - stack.len()..].copy_from_slice(stack);
        mem.frame_mut(code_pt)?[0] = rx | code_flags;
        let stack_table = mem.frame_mut(stack_pt)?;
        stack_table[STACK_LEAF] = low | stack_flags;
        stack_table[STACK_LEAF + 1] = high | stack_flags;
        let dir = mem.frame_mut(pd)?;
        dir[0] = code_pt | sparse::TABLE;
        dir[STACK_DIR] = stack_pt | sparse::TABLE;
        mem.frame_mut(pdpt)?[0] = pd | sparse::TABLE;

        // A lost owner, an altered supervisor chain or a conflicting slot
        // leaves the entire high subtree unreachable. No fallible work or
        // partial translation remains after the single store to the PML4.
        if !still_owned() || !self.validate(mem) {
            return None;
        }
        let slot = &mut mem.frame_mut(self.address())?[SLOT];
        if *slot != 0 {
            return None;
        }
        *slot = pdpt | sparse::TABLE;
        Some(())
    }
}

fn bytes(frame: &mut [u64; ENTRIES]) -> &mut [u8] {
    // SAFETY: this exclusive borrow covers exactly one zeroed data frame.
    // A byte slice has no extra alignment or validity requirements.
    unsafe { core::slice::from_raw_parts_mut(frame.as_mut_ptr().cast::<u8>(), PAGE_SIZE) }
}
