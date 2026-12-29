//! Install the immutable initial contents of a stopped console in one
//! fresh, leased table. No writable user alias exists during initialization.
use super::*;

const PAGE: u64 = PAGE_SIZE as u64;
const HARDWARE: u64 = (1 << 5) | (1 << 6); // Accessed and dirty bits.

/// One validated, page-aligned interval, including any uninitialized data.
#[derive(Clone, Copy)]
pub struct Initial<'a> {
    start: u64,
    end: u64,
    bits: u64,
    data: &'a [u8],
    offset: u64,
}

impl<'a> Initial<'a> {
    /// Reserve an exact prefix, initialized slice and zero-filled suffix.
    /// Reject unsupported permissions before any user page is touched.
    pub fn new(start: u64, len: u64, prot: u64, offset: u64, data: &'a [u8]) -> Option<Self> {
        let end = start.checked_add(len)?;
        if start < BASE
            || end > END
            || len == 0
            || len > SIZE
            || (start | len) & (PAGE - 1) != 0
            || offset.checked_add(data.len() as u64)? > len
            || !matches!(prot, 1 | 3 | 5)
        {
            return None;
        }
        Some(Self {
            start,
            end,
            bits: Protection::isolated(prot).flags()?,
            data,
            offset,
        })
    }

    fn fill(&self, at: u64, words: &mut [u64; ENTRIES]) {
        let page = at - self.start;
        let first = page.max(self.offset);
        let last = (page + PAGE).min(self.offset + self.data.len() as u64);
        if first >= last {
            words.fill(0);
            return;
        }
        let src = (first - self.offset) as usize;
        let dst = (first - page) as usize;
        let n = (last - first) as usize;
        // SAFETY: the whole aligned frame is exclusively borrowed for this
        // initialization. All bit patterns are valid u64 values.
        const _: () = assert!(core::mem::size_of::<[u64; ENTRIES]>() == PAGE_SIZE);
        let bytes =
            unsafe { core::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), PAGE_SIZE) };
        bytes[..dst].fill(0);
        bytes[dst..dst + n].copy_from_slice(&self.data[src..src + n]);
        bytes[dst + n..].fill(0);
    }
}

impl Overlay {
    fn target(&self, at: u64) -> u64 {
        self.shadows
            .binary_search_by_key(&at, |p| p.0)
            .map_or(at, |i| self.shadows[i].1)
    }

    fn fresh_directory(&self, mem: &dyn FrameMemory, root: u64, table: u64) -> bool {
        directory(mem, root) == Some(self.dir)
            && mem
                .frame(self.dir)
                .is_some_and(|pd| pd[(self.base() / SIZE) as usize] & !HARDWARE == table | MAP)
    }

    fn fresh_leaf(&self, table: &[u64; ENTRIES]) -> bool {
        let mut shadow = self.shadows.iter().peekable();
        for (index, &value) in table.iter().enumerate() {
            let at = self.base() + index as u64 * PAGE;
            let frame = shadow.next_if(|&&(addr, _)| addr == at).map_or(at, |p| p.1);
            if value & !HARDWARE != frame | PRESENT | WRITABLE {
                return false;
            }
        }
        shadow.next().is_none()
    }

    /// Publish a complete ordered image only in an untouched, private
    /// single-table overlay. Keep the scheduler lock and the physical lease
    /// until after the final TLB invalidation. The caller must discard a
    /// failed root, including any unpublished private data.
    pub fn install_image(
        &self,
        mem: &mut dyn FrameMemory,
        root: u64,
        spans: &[Initial<'_>],
        owner: impl Fn(&dyn FrameMemory) -> bool,
    ) -> Option<usize> {
        if !self.single() || self.independent || !(1..=ENTRIES).contains(&spans.len()) {
            return None;
        }
        let table = self.slots[0].1;
        let base = self.base();
        if !owner(mem)
            || !self.fresh_directory(mem, root, table)
            || !self.fresh_leaf(mem.frame(table)?)
        {
            return None;
        }
        let mut floor = base;
        let mut pages = 0;
        for span in spans {
            if span.start < floor || span.end > base + SIZE {
                return None;
            }
            for at in (span.start..span.end).step_by(PAGE_SIZE) {
                mem.frame(self.target(at))?;
                pages += 1;
            }
            floor = span.end;
        }
        // Failures, including partial writes and revocation, cannot leave
        // even the first leaf visible to an application. Firmware holes use
        // the overlay's private shadow, never the old identity address.
        for span in spans {
            for at in (span.start..span.end).step_by(PAGE_SIZE) {
                span.fill(at, mem.frame_mut(self.target(at))?);
            }
        }
        if !owner(mem) || !self.fresh_directory(mem, root, table) {
            return None;
        }
        let leaf = mem.frame_mut(table)?;
        if !self.fresh_leaf(leaf) {
            return None;
        }
        // No fallible operation remains after publishing the first PTE.
        for span in spans {
            let lo = ((span.start - base) / PAGE) as usize;
            let hi = ((span.end - base) / PAGE) as usize;
            for entry in &mut leaf[lo..hi] {
                *entry = (*entry & ADDR_MASK) | span.bits;
            }
        }
        Some(pages)
    }
}

#[cfg(test)]
mod tests;
