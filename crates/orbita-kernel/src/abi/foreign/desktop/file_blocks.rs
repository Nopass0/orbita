//! Private overlay data never enters any user page table. The caller has
//! just passed library_root(), including ownership and a zero active COW
//! debt. Allocation and release run on the BSP outside user execution.
use super::scheduler;
use alloc::boxed::Box;
use orbita_linux_abi::kernel::{BLOCK_PAGES, FileBlock};
use orbita_mm::{PAGE_SIZE, PageFrame, PhysAddr};

struct Frames {
    pages: [u64; BLOCK_PAGES],
    count: usize,
}

pub(super) fn allocate() -> Option<Box<dyn FileBlock>> {
    // Account for parked families and outstanding sparse writes. A short
    // batch is also possible if the frame ledger cannot issue a full run.
    if scheduler::available_frames() < BLOCK_PAGES as u64 {
        return None;
    }
    let mut frames = Frames {
        pages: [0; BLOCK_PAGES],
        count: 0,
    };
    frames.count = orbita_mm::allocate_persistent_batch(&mut frames.pages);
    if frames.count != BLOCK_PAGES {
        return None;
    }
    Some(Box::new(frames))
}

impl FileBlock for Frames {
    fn page(&self, index: usize) -> &[u8; PAGE_SIZE] {
        let address = self.pages[index];
        // SAFETY: the frame allocator zeroed every byte of this owned,
        // identity-mapped page. A reference cannot outlive its owner.
        unsafe { &*(address as *const [u8; PAGE_SIZE]) }
    }

    fn page_mut(&mut self, index: usize) -> &mut [u8; PAGE_SIZE] {
        let address = self.pages[index];
        // SAFETY: each issued frame is distinct. These frames have no
        // other mappings available to processes or mutable borrowers.
        unsafe { &mut *(address as *mut [u8; PAGE_SIZE]) }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        for &address in &self.pages[..self.count] {
            orbita_mm::free_persistent_frame(PageFrame {
                start: PhysAddr(address),
            });
        }
    }
}
