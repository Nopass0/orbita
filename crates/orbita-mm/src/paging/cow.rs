//! Fork shares only APP data frames. The page-table chain stays private.
use super::*;
use alloc::collections::BTreeMap;

// Software-available bit in a 4 KiB PTE. Read-only alone never grants writes.
const COW: u64 = 1 << 9;
const ACCESS: u64 = PRESENT | USER | WRITABLE;
const STEP: u64 = PAGE_SIZE as u64;

/// Tracks mappings in one process family. A private frame has one implicit
/// owner. Fork materializes its counter before publishing either COW PTE.
/// The last owner stays tracked until teardown, so faults never touch the heap.
pub struct CowRegion {
    start: u64,
    end: u64,
    refs: BTreeMap<u64, usize>,
}

/// Result of servicing a write-protection fault.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolution {
    /// A new private frame was populated.
    Copied,
    /// No other mapping remained.
    Promoted,
}

fn directory(mem: &dyn FrameMemory, root: u64) -> Option<u64> {
    let mut frame = root;
    for _ in 0..2 {
        let e = mem.frame(frame)?[0];
        if e & (ACCESS | HUGE) != ACCESS {
            return None;
        }
        frame = e & ADDR_MASK;
    }
    Some(frame)
}

fn table(mem: &dyn FrameMemory, pd: u64, va: u64) -> Option<u64> {
    let e = mem.frame(pd)?[(va / PAGE_SIZE_2M) as usize];
    (e & (ACCESS | HUGE) == ACCESS).then_some(e & ADDR_MASK)
}

impl CowRegion {
    /// The reservation consists of whole page tables in the first GiB.
    pub fn new(layout: UserSpaceLayout) -> Option<Self> {
        let end = layout.base.checked_add(layout.size)?;
        if !layout.is_valid() || end > PAGE_SIZE_2M * ENTRIES as u64 || end % PAGE_SIZE_2M != 0 {
            return None;
        }
        Some(Self {
            start: layout.base,
            end,
            refs: BTreeMap::new(),
        })
    }

    /// Maximum additional frames needed if all current owners write.
    /// Each group keeps one original frame and needs N - 1 copies.
    pub fn pending_copies(&self) -> usize {
        self.refs.values().map(|n| n - 1).sum()
    }

    /// Budget for an additional APP image, including private tables on fork.
    /// Check before committing, since a supervisor copyout cannot fail midway
    /// through a faulting instruction while holding kernel locks.
    pub fn required_capacity(&self, fork: bool) -> usize {
        let pages = ((self.end - self.start) / STEP) as usize;
        let tables = if fork { 3 + pages / ENTRIES } else { 0 };
        self.pending_copies() + pages + tables
    }

    /// Exec needs a zero page before commit. Only the current process's
    /// private heap can be counted toward faults after the image swap.
    pub fn can_replace(&self, free: u64, releasing: u64) -> bool {
        free != 0 && free.saturating_add(releasing) >= self.required_capacity(false) as u64
    }

    /// Prepare the child's tables before modifying the parent. The caller
    /// owns all table allocations even on failure and flushes the parent TLB.
    pub fn fork(&mut self, mem: &mut dyn FrameMemory, root: u64) -> Option<u64> {
        let parent = directory(mem, root)?;
        let (child, pd) = clone_low_chain(mem, root)?;
        let regions = (self.start..self.end).step_by(PAGE_SIZE_2M as usize);
        for va in regions.clone() {
            let src = table(mem, parent, va)?;
            let dst = mem.alloc_frame()?;
            mem.frame_mut(pd)?[(va / PAGE_SIZE_2M) as usize] = dst | ACCESS;
            for i in 0..ENTRIES {
                let entry = mem.frame(src)?[i];
                let mode = entry & (WRITABLE | COW);
                if entry & (PRESENT | USER) != PRESENT | USER || (mode != WRITABLE && mode != COW) {
                    return None;
                }
                mem.frame_mut(dst)?[i] = (entry & !WRITABLE) | COW;
            }
        }
        // No fallible allocations of physical frames after this point.
        for va in regions {
            let src = table(mem, parent, va).unwrap();
            for entry in mem.frame_mut(src).unwrap() {
                *self.refs.entry(*entry & ADDR_MASK).or_insert(1) += 1;
                *entry = (*entry & !WRITABLE) | COW;
            }
        }
        Some(child)
    }

    /// Resolve exactly a present write fault (supervisor or user). The copy
    /// callback receives the aligned virtual source and returns a populated,
    /// uniquely owned physical frame. Invalidate the translation on success.
    pub fn resolve(
        &mut self,
        mem: &mut dyn FrameMemory,
        root: u64,
        address: u64,
        error: u64,
        copy: impl FnOnce(u64) -> Option<u64>,
    ) -> Option<Resolution> {
        if !matches!(error, 3 | 7) || !(self.start..self.end).contains(&address) {
            return None;
        }
        let va = page_of(Virt(address));
        let pt = table(mem, directory(mem, root)?, va)?;
        let entry = &mut mem.frame_mut(pt)?[index_at(Virt(va), 3)];
        if *entry & (ACCESS | COW) != PRESENT | USER | COW {
            return None;
        }
        let count = self.refs.get_mut(&(*entry & ADDR_MASK))?;
        let result = if *count > 1 {
            let new = copy(va)?;
            *entry = (*entry & !ADDR_MASK) | new;
            *count -= 1;
            Resolution::Copied
        } else {
            Resolution::Promoted
        };
        *entry = (*entry & !COW) | WRITABLE;
        Some(result)
    }

    /// Replace a validated executable's old image with aliases of one fresh
    /// zeroed frame. The caller must reload CR3 before accessing the image.
    pub fn reset_zeroed(
        &mut self,
        mem: &mut dyn FrameMemory,
        root: u64,
        zero: u64,
        free: impl FnMut(u64),
    ) {
        self.replace(mem, root, Some(zero), free);
        self.refs
            .insert(zero, ((self.end - self.start) / STEP) as usize);
    }

    /// Drop an inactive mapping before freeing its page tables. Restore
    /// bootstrap identity leaves for the next root launch. The firmware APP
    /// reservation never belongs to the persistent frame allocator.
    pub fn release(&mut self, mem: &mut dyn FrameMemory, root: u64, free: impl FnMut(u64)) {
        self.replace(mem, root, None, free);
    }

    fn replace(
        &mut self,
        mem: &mut dyn FrameMemory,
        root: u64,
        zero: Option<u64>,
        mut free: impl FnMut(u64),
    ) {
        let pd = directory(mem, root).unwrap();
        for base in (self.start..self.end).step_by(PAGE_SIZE_2M as usize) {
            let pt = table(mem, pd, base).unwrap();
            for (i, entry) in mem.frame_mut(pt).unwrap().iter_mut().enumerate() {
                let frame = *entry & ADDR_MASK;
                *entry = match zero {
                    Some(zero) => zero | PRESENT | USER | COW,
                    None => (base + i as u64 * STEP) | ACCESS,
                };
                if let Some(n) = self.refs.get_mut(&frame) {
                    *n -= 1;
                    if *n != 0 {
                        continue;
                    }
                    self.refs.remove(&frame);
                }
                if !(self.start..self.end).contains(&frame) {
                    free(frame);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_reserves_zero_page_before_reclaiming_the_callers_heap() {
        let cow = CowRegion::new(UserSpaceLayout {
            base: 0x1000_0000,
            size: 16 * 1024 * 1024,
        }).unwrap();
        assert!(cow.can_replace(4096, 0));
        assert!(cow.can_replace(512, 3584));
        assert!(!cow.can_replace(512, 3583));
        assert!(!cow.can_replace(0, 8192));
    }
}
