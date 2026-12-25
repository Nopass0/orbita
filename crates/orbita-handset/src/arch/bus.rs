//! Device transport. QEMU virt without an IOMMU, coherent DMA to normal memory.
use alloc::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use core::arch::asm;
use core::ptr::NonNull;
use orbita_handset::board::{Board, MMIO, SLOT};
use virtio_drivers::transport::mmio::{MmioTransport, VirtIOHeader};
use virtio_drivers::{BufferDirection, Hal, PhysAddr};

pub type Port = MmioTransport<'static>;
pub struct Memory;

fn layout(pages: usize) -> Layout {
    assert!(pages != 0);
    Layout::from_size_align(pages.checked_mul(4096).expect("DMA overflow"), 4096).expect("DMA size")
}

pub fn sync() {
    // MMIO is outside the normal-memory shareability domain.
    unsafe {
        asm!("dmb sy", options(nostack, preserves_flags));
    }
}

// SAFETY: The heap, stack, image and MMIO mappings are static and identity
// mapped. The heap is contiguous physical memory. PCI and IOMMU are not used.
// The queue driver owns each buffer until completion, with full DMA barriers.
unsafe impl Hal for Memory {
    fn dma_alloc(pages: usize, _: BufferDirection, platform: bool) -> (PhysAddr, NonNull<u8>) {
        assert!(!platform, "IOMMU unsupported");
        let layout = layout(pages);
        let ptr = NonNull::new(unsafe { alloc_zeroed(layout) })
            .unwrap_or_else(|| handle_alloc_error(layout));
        sync();
        (ptr.as_ptr() as u64, ptr)
    }

    unsafe fn dma_dealloc(addr: PhysAddr, ptr: NonNull<u8>, pages: usize, platform: bool) -> i32 {
        assert!(!platform && addr == ptr.as_ptr() as u64);
        sync();
        unsafe { dealloc(ptr.as_ptr(), layout(pages)) }
        0
    }

    unsafe fn mmio_phys_to_virt(_: PhysAddr, _: usize) -> NonNull<u8> {
        panic!("PCI BAR on MMIO-only bus")
    }

    unsafe fn share(buf: NonNull<[u8]>, _: BufferDirection, platform: bool) -> PhysAddr {
        assert!(!platform);
        sync();
        buf.as_ptr().cast::<u8>() as u64
    }

    unsafe fn unshare(_: PhysAddr, _: NonNull<[u8]>, _: BufferDirection, _: bool) {
        sync();
    }
}

/// # Safety
/// Call once after memory initialization. No other driver may probe these slots.
pub unsafe fn probe(board: Board) -> impl Iterator<Item = Port> {
    (0..32)
        .rev()
        .filter(move |i| board.slots & (1 << i) != 0)
        .filter_map(|i| {
            let ptr = NonNull::new((MMIO + i * SLOT) as *mut VirtIOHeader)?;
            // SAFETY: Every slot appears at most once in the validated DTB.
            // Zero device identifiers (empty slots) are rejected by new().
            unsafe { MmioTransport::new(ptr, SLOT) }.ok()
        })
}
