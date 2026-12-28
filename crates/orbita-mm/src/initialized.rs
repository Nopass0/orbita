//! Initialize private data frames before a mapping can publish them.
use super::{PAGE_SIZE, PERSISTENT_FRAMES, PersistentFrameAllocator};
use core::ptr;

/// Allocate private frames in output order with a copy of `bytes` followed
/// by zeros. An input larger than the requested capacity returns zero
/// without allocating. On exhaustion only the returned prefix of `output`
/// is written and owned by the caller, with the corresponding data prefix.
pub fn allocate_initialized_batch(output: &mut [u64], bytes: &[u8]) -> usize {
    PERSISTENT_FRAMES
        .lock()
        .as_mut()
        .map_or(0, |pool| pool.allocate_initialized_batch(output, bytes))
}

impl PersistentFrameAllocator {
    // Sources are live pages of a stopped root. Borrow all of them before
    // locking the pool, so the copy cannot call back into the allocator.
    pub(crate) fn allocate_copied_batch(
        &mut self,
        output: &mut [u64],
        sources: &[&[u64; crate::paging::ENTRIES]],
    ) -> usize {
        if sources.len() != output.len() {
            return 0;
        }
        let count = self.take_batch(output);
        for (&dst, &src) in output[..count].iter().zip(sources) {
            // SAFETY: the allocator owns each new identity-mapped frame
            // exclusively. Live pages cannot be issued again, including
            // repeated sources. Write every word before returning a frame.
            unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst as *mut u64, src.len()) };
        }
        count
    }

    fn allocate_initialized_batch(&mut self, output: &mut [u64], mut bytes: &[u8]) -> usize {
        if bytes.is_empty() {
            return self.allocate_batch(output);
        }
        if bytes.len().div_ceil(PAGE_SIZE) > output.len() {
            return 0;
        }
        let count = self.take_batch(output);
        // Only ascending neighbours preserve the order of the input bytes.
        for run in output[..count].chunk_by(|&a, &b| a.checked_add(PAGE_SIZE as u64) == Some(b)) {
            let size = run.len() * PAGE_SIZE;
            let copied = bytes.len().min(size);
            let dst = run[0] as *mut u8;
            // SAFETY: this contiguous run is identity mapped, newly owned
            // and disjoint from the live input. Initialize every byte before
            // releasing the pool lock or returning any page to the caller.
            unsafe {
                if copied != 0 {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), dst, copied);
                }
                if copied < size {
                    ptr::write_bytes(dst.add(copied), 0, size - copied);
                }
            }
            bytes = &bytes[copied..];
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MemoryRegion, MemoryRegionKind, PageFrame, PhysAddr};

    #[repr(C, align(4096))]
    struct Ram([u8; 6 * PAGE_SIZE]);

    impl Ram {
        fn region(&mut self, start: usize, pages: usize) -> MemoryRegion {
            let at = self.0.as_mut_ptr() as u64 + (start * PAGE_SIZE) as u64;
            MemoryRegion {
                start: PhysAddr(at),
                len_bytes: (pages * PAGE_SIZE) as u64,
                kind: MemoryRegionKind::Usable,
            }
        }
    }

    #[test]
    fn copied_pages_keep_logical_order_across_holes_reversals_and_short_batches() {
        let mut ram = Ram([0xa5; 6 * PAGE_SIZE]);
        let base = ram.0.as_mut_ptr() as u64;
        let regions = [ram.region(4, 1), ram.region(2, 1), ram.region(1, 1)];
        let mut pool = PersistentFrameAllocator::new(&regions, 0, 0);
        let one = [0x1111_1111_1111_1111; crate::paging::ENTRIES];
        let two = [0x2222_2222_2222_2222; crate::paging::ENTRIES];
        let pages = [&one, &two, &one, &two];
        let mut frames = [u64::MAX; 4];
        let before = pool.cursor();
        assert_eq!(pool.allocate_copied_batch(&mut frames, &pages[..3]), 0);
        assert_eq!(pool.allocate_copied_batch(&mut frames[..3], &pages), 0);
        assert_eq!(pool.cursor(), before);
        assert_eq!(pool.allocate_copied_batch(&mut frames, &pages), 3);
        assert_eq!(
            frames[..3],
            [4u64, 2, 1].map(|i| base + i * PAGE_SIZE as u64)
        );
        assert_eq!(frames[3], u64::MAX);
        let expected = [0xa5, 0x11, 0x22, 0xa5, 0x11, 0xa5];
        for (page, value) in ram.0.chunks_exact(PAGE_SIZE).zip(expected) {
            assert_eq!(page, &[value; PAGE_SIZE]);
        }
        assert_eq!(pool.stats(), (0, 3));
    }

    #[test]
    fn initialized_batches_preserve_order_across_holes_and_reversed_frames() {
        let mut ram = Ram([0xa5; 6 * PAGE_SIZE]);
        let base = ram.0.as_mut_ptr() as u64;
        let regions = [ram.region(3, 2), ram.region(1, 1), ram.region(0, 1)];
        let mut pool = PersistentFrameAllocator::new(&regions, 0, 0);
        let mut input = [0; 3 * PAGE_SIZE + 17];
        for (i, page) in input.chunks_mut(PAGE_SIZE).enumerate() {
            page.fill(1 + i as u8);
        }
        let mut frames = [0; 4];
        assert_eq!(pool.allocate_initialized_batch(&mut frames, &input), 4);
        assert_eq!(frames, [3u64, 4, 1, 0].map(|i| base + i * PAGE_SIZE as u64));
        let mut pages = ram.0.chunks_exact(PAGE_SIZE);
        let tail = pages.next().unwrap();
        assert_eq!(&tail[..17], &[4; 17]);
        assert!(tail[17..].iter().all(|&b| b == 0));
        for value in [3, 0xa5, 1, 2, 0xa5] {
            assert_eq!(pages.next().unwrap(), &[value; PAGE_SIZE]);
        }
    }

    #[test]
    fn short_batches_return_only_the_owned_prefix_and_clear_recycled_tails() {
        let mut ram = Ram([0xa5; 6 * PAGE_SIZE]);
        let base = ram.0.as_mut_ptr() as u64;
        let mut pool = PersistentFrameAllocator::new(&[ram.region(0, 3)], 0, 0);
        let mut frames = [u64::MAX; 4];
        let input = [0x69; 4 * PAGE_SIZE];
        assert_eq!(pool.allocate_initialized_batch(&mut frames, &input), 3);
        assert_eq!(frames[3], u64::MAX);
        assert_eq!(&ram.0[..3 * PAGE_SIZE], &input[..3 * PAGE_SIZE]);
        assert_eq!(pool.stats(), (0, 3));
        assert_eq!(pool.available(), 0);
        for &addr in &frames[..3] {
            let f = PageFrame {
                start: PhysAddr(addr),
            };
            assert!(pool.free_frame(f));
            assert!(!pool.free_frame(f));
        }
        assert_eq!(pool.stats(), (3, 0));
        assert_eq!(pool.allocate_initialized_batch(&mut frames, b"file"), 3);
        assert_eq!(frames[3], u64::MAX);
        // Recycled frames can span multiple ledger blocks in either order.
        let first = (frames[0] - base) as usize;
        assert!(ram.0[..first].iter().all(|&b| b == 0));
        assert_eq!(&ram.0[first..first + 4], b"file");
        assert!(ram.0[first + 4..3 * PAGE_SIZE].iter().all(|&b| b == 0));
        assert!(ram.0[3 * PAGE_SIZE..].iter().all(|&b| b == 0xa5));
        assert_eq!(pool.stats(), (0, 3));
    }

    #[test]
    fn excess_input_never_allocates_and_empty_input_clears_the_batch() {
        let mut ram = Ram([0xa5; 6 * PAGE_SIZE]);
        let mut pool = PersistentFrameAllocator::new(&[ram.region(0, 2)], 0, 0);
        let mut frames = [u64::MAX; 2];
        let cursor = pool.cursor();
        assert_eq!(pool.allocate_initialized_batch(&mut [], b"x"), 0);
        let excess = [0; 2 * PAGE_SIZE + 1];
        assert_eq!(pool.allocate_initialized_batch(&mut frames, &excess), 0);
        assert_eq!(frames, [u64::MAX; 2]);
        assert_eq!(pool.cursor(), cursor);
        assert_eq!(pool.stats(), (0, 0));
        assert!(ram.0.iter().all(|&b| b == 0xa5));
        assert_eq!(pool.allocate_initialized_batch(&mut frames, &[]), 2);
        assert!(ram.0[..2 * PAGE_SIZE].iter().all(|&b| b == 0));
        assert!(ram.0[2 * PAGE_SIZE..].iter().all(|&b| b == 0xa5));
    }

    #[test]
    fn first_rx_fault_installs_one_initialized_leaf_and_reclaims_all_frames() {
        use crate::paging::{
            ENTRIES, FrameMemory, NO_EXEC, PageTableMapper, Phys, USER, Virt, WRITABLE, sparse,
        };

        #[repr(C, align(4096))]
        struct Pages([[u64; ENTRIES]; 5]);

        impl Pages {
            fn index(&self, frame: u64) -> Option<usize> {
                let offset = frame.checked_sub(self.0.as_ptr() as u64)?;
                offset
                    .is_multiple_of(PAGE_SIZE as u64)
                    .then_some(offset as usize / PAGE_SIZE)
            }
        }

        impl FrameMemory for Pages {
            fn alloc_frame(&mut self) -> Option<u64> {
                None
            }
            fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
                self.0.get(self.index(frame)?)
            }
            fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
                let index = self.index(frame)?;
                self.0.get_mut(index)
            }
        }

        // Exactly one free data page plus its private page tables. The
        // physical addresses are the allocator's aligned host addresses.
        let mut ram = Pages([[u64::MAX; ENTRIES]; 5]);
        ram.0[0].fill(0);
        let root = ram.0.as_mut_ptr() as u64;
        let page = PAGE_SIZE as u64;
        let region = MemoryRegion {
            start: PhysAddr(root + page),
            len_bytes: 4 * page,
            kind: MemoryRegionKind::Usable,
        };
        let mut pool = PersistentFrameAllocator::new(&[region], 0, 0);
        let at = sparse::BASE + sparse::LIMIT - page;
        let rx = sparse::Protection::isolated(5);
        let rwx = sparse::Protection::isolated(7);
        assert!(sparse::prepare_commit(&mut ram, root, at, page, rwx).is_none());
        assert_eq!(sparse::required(&ram, root, at, page), Some(4));
        let mut fresh = [0; 4];
        assert_eq!(pool.allocate_batch(&mut fresh[..3]), 3);
        assert_eq!(
            pool.allocate_initialized_batch(&mut fresh[3..], &[0xa7; PAGE_SIZE]),
            1
        );
        let leaf = fresh[3];
        assert!(
            fresh[..3]
                .iter()
                .all(|&f| ram.frame(f).unwrap().iter().all(|&word| word == 0))
        );
        assert!(
            ram.frame(leaf)
                .unwrap()
                .iter()
                .all(|&word| word == u64::from_ne_bytes([0xa7; 8]))
        );
        assert!(!sparse::accessible(&ram, root, at));
        let plan = sparse::prepare_commit(&mut ram, root, at, page, rx).unwrap();
        assert_eq!((plan.frame_count(), plan.data_frame_start()), (4, Some(3)));
        assert!(plan.commit(&fresh[..3]).is_none());
        assert!(!sparse::accessible(&ram, root, at));
        sparse::prepare_commit(&mut ram, root, at, page, rx)
            .unwrap()
            .commit(&fresh)
            .unwrap();
        assert!(sparse::prepare_commit(&mut ram, root, at, page, rx).is_none());
        let (frame, flags) = PageTableMapper::new(root)
            .translate(&ram, Virt(at))
            .unwrap();
        assert_eq!(frame, Phys(leaf));
        assert_eq!(flags & (NO_EXEC | WRITABLE | USER), USER);
        assert!(sparse::executable(&ram, root, at + page - 1));
        assert!(sparse::readable(&ram, root, at, page));
        assert!(!sparse::writable(&ram, root, at, 1));
        assert!(sparse::protect(&mut ram, root, at, page, rwx).is_none());
        assert!(!sparse::executable(&ram, root, at - 1));
        assert!(!sparse::executable(&ram, root, at + page));
        assert_eq!(
            pool.allocate_initialized_batch(&mut [0], &[0xcc; PAGE_SIZE]),
            0
        );
        let released = sparse::unmap(&mut ram, root, at, page, |f| {
            assert!(pool.free_frame(PageFrame { start: PhysAddr(f) }));
        });
        assert_eq!(released, Some(4));
        assert_eq!(pool.stats(), (4, 0));
        assert!(!sparse::accessible(&ram, root, at));
        assert_eq!(pool.allocate_batch(&mut fresh), 4);
        assert!(
            fresh
                .iter()
                .all(|&f| ram.frame(f).unwrap().iter().all(|&word| word == 0))
        );
    }
}
