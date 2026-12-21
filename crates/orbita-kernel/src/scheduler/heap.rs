//! Private extension pages. An active root belongs exclusively to the BSP
//! while changing its mappings. AP submissions resume only after a CR3 load.
use super::*;
use crate::abi::CloneFrames;
use orbita_arch_x86_64::cpu::read_cr3;
use orbita_mm::{
    PAGE_SIZE,
    paging::{FrameMemory, arena},
};

#[derive(Default)]
pub(super) struct PrivateHeap {
    root: u64,
    pages: usize,
    frames: Vec<u64>,
}

fn replace(root: u64, entry: u64) -> u64 {
    let mut access = CloneFrames::new();
    let table = access.frame_mut(root).expect("owned address space");
    let old = core::mem::replace(&mut table[arena::SLOT], entry);
    if root == read_cr3() {
        // SAFETY: the active root is unchanged outside the private slot.
        unsafe { crate::paging_setup::switch_cr3(root) };
    }
    old
}

impl Drop for PrivateHeap {
    fn drop(&mut self) {
        if self.pages != 0 {
            replace(self.root, 0);
        }
        for frame in self.frames.drain(..) {
            free_frame(frame);
        }
    }
}

impl PrivateHeap {
    pub(super) fn releasable(&self) -> u64 {
        self.frames.len() as u64
    }

    fn grow(&mut self, root: u64, bytes: u64, reserved: usize) -> Option<u64> {
        if self.pages != 0 && self.root != root {
            return None;
        }
        let new = arena::extend(self.pages, bytes)?;
        let old = self.frames.len();
        let count = arena::footprint(new)?.checked_sub(old)?;
        if count.checked_add(reserved)? as u64 > available_frames() {
            return None;
        }
        self.frames.try_reserve(count).ok()?;
        self.frames.resize(old + count, 0);
        let mut allocated = old;
        for chunk in self.frames[old..].chunks_mut(64) {
            let n = orbita_mm::allocate_persistent_batch(chunk);
            allocated += n;
            if n != chunk.len() {
                break;
            }
        }
        self.frames.truncate(allocated);
        let Some(base) =
            arena::publish(&mut CloneFrames::new(), root, self.pages, new, &self.frames)
        else {
            for f in self.frames.drain(old..) {
                free_frame(f);
            }
            return None;
        };
        self.root = root;
        self.pages = new;
        Some(base)
    }

    pub(super) fn fork(&self, child: u64, reserved: usize) -> Option<Self> {
        // clone_low_chain leaves the private slot empty. Never install a
        // child's heap in a root that already owns a mapping there.
        if CloneFrames::new().frame(child)?[arena::SLOT] != 0 {
            return None;
        }
        let mut copy = Self::default();
        if self.pages != 0 {
            copy.grow(child, (self.pages * PAGE_SIZE) as u64, reserved)?;
            for i in 0..self.pages {
                let src = arena::data(&self.frames, i)?;
                let dst = arena::data(&copy.frames, i)?;
                // SAFETY: disjoint identity-mapped frames, stopped parent and child.
                unsafe {
                    core::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, PAGE_SIZE)
                };
            }
        }
        Some(copy)
    }
}

// Nested synchronous children temporarily share the low root but must never
// see a parent's upper pages. Detach and restore the whole private subtree.
static NESTED: Mutex<Vec<(u64, PrivateHeap)>> = Mutex::new(Vec::new());
pub(super) fn suspend() {
    let entry = replace(read_cr3(), 0);
    NESTED.lock().push((entry, PrivateHeap::default()));
}
pub(super) fn resume() {
    let (entry, heap) = NESTED.lock().pop().expect("paired nested run");
    drop(heap);
    replace(read_cr3(), entry);
}

pub(crate) fn grow_heap(bytes: u64) -> Option<u64> {
    let root = read_cr3();
    let mut guard = SCHEDULER.lock();
    let sched = guard.as_mut()?;
    let pid = sched.current;
    if sched.table.slot(pid)?.pml4 != root {
        return None;
    }
    let reserved = sched.cow.pending_copies();
    let address = if suspended() {
        NESTED.lock().last_mut()?.1.grow(root, bytes, reserved)?
    } else {
        sched
            .states
            .iter_mut()
            .find(|s| s.pid == pid)?
            .heap
            .grow(root, bytes, reserved)?
    };
    // SAFETY: this is the caller's current root with new user mappings.
    unsafe { crate::paging_setup::switch_cr3(root) };
    Some(address)
}
