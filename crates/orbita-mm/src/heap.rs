//! Operations on the address-ordered kernel free list. The allocator mutex
//! must be held for each operation. Free blocks always have an aligned size
//! and room for both a header and a link.
use super::{BLOCK_OVERHEAD, BlockHeader, FreeList, MIN_BLOCK_SIZE, next_of, set_next_of};
use core::alloc::Layout;
use core::ptr::{self, NonNull};

// A prefix too short to hold a free block is exactly one word. Record it
// in the low bit of the *allocated* size, without increasing the overhead
// of any allocation. The stored extent starts at the inline header and
// includes any unsplittable suffix. Free sizes never carry this flag.
const PREFIX: usize = 1;
const _: () = assert!(MIN_BLOCK_SIZE == 2 * BLOCK_OVERHEAD && BLOCK_OVERHEAD > 1);

fn span(size: usize) -> Option<usize> {
    let mask = BLOCK_OVERHEAD - 1;
    let payload = size.max(1).checked_add(mask)? & !mask;
    payload.checked_add(BLOCK_OVERHEAD)
}

type Link = Option<NonNull<BlockHeader>>;

impl FreeList {
    /// Relink the successor of a free node, or replace the head.
    unsafe fn link(&mut self, previous: Link, next: Link) {
        if let Some(node) = previous {
            // SAFETY: parent is still linked and has one writable link word.
            unsafe { set_next_of(node.as_ptr(), next) };
        } else {
            self.head = next;
        }
    }

    /// Find a fitting block. Compute the required span before forming any
    /// pointers that would extend past the candidate or the heap.
    pub(super) unsafe fn allocate(&mut self, layout: Layout) -> *mut u8 {
        let Some(needed) = span(layout.size()) else {
            return ptr::null_mut();
        };
        let align = layout.align().max(BLOCK_OVERHEAD);
        let mut previous = None;
        let mut cursor = self.head;
        while let Some(node) = cursor {
            let block = node.as_ptr();
            // SAFETY: every free block contains an initialized header and link.
            let (size, next, start) =
                unsafe { ((*block).size, next_of(block), block.add(1).cast::<u8>()) };
            let gap = start.align_offset(align);
            if needed > size || gap > size - needed {
                previous = cursor;
                cursor = next;
                continue;
            }

            // SAFETY: gap + needed fits and both are multiples of one word.
            let header = unsafe { block.cast::<u8>().add(gap).cast::<BlockHeader>() };
            let remainder = size - gap - needed;
            let mut used = needed;
            let mut after = next;
            self.blocks -= 1;
            if remainder >= MIN_BLOCK_SIZE {
                // SAFETY: the split leaves space for a header and a link.
                unsafe {
                    let tail = header.cast::<u8>().add(needed).cast::<BlockHeader>();
                    (*tail).size = remainder;
                    set_next_of(tail, next);
                    after = Some(NonNull::new_unchecked(tail));
                }
                self.blocks += 1;
            } else {
                used += remainder;
            }

            let pad = if gap >= MIN_BLOCK_SIZE {
                // SAFETY: the original node remains linked with a smaller extent.
                unsafe {
                    (*block).size = gap;
                    set_next_of(block, after);
                }
                self.blocks += 1;
                0
            } else {
                // SAFETY: replace the old free node with its tail or successor.
                unsafe { self.link(previous, after) };
                gap
            };
            self.bytes -= used + pad;
            // SAFETY: the header and payload are now disjoint from all free nodes.
            unsafe {
                (*header).size = used | usize::from(pad != 0);
                return header.add(1).cast();
            }
        }
        ptr::null_mut()
    }

    /// Insert a disjoint aligned extent, coalescing both neighbours.
    unsafe fn put(&mut self, start: *mut BlockHeader, mut size: usize) {
        let mut previous = None;
        let mut next = self.head;
        while let Some(node) = next {
            if node.as_ptr() >= start {
                break;
            }
            previous = next;
            // SAFETY: node is a member of this free list.
            next = unsafe { next_of(node.as_ptr()) };
        }
        self.bytes += size;
        self.blocks += 1;
        // SAFETY: all extents are inside this allocator and remain exclusive.
        // Consume a successor's link before reusing its former storage.
        unsafe {
            if let Some(succ) = next
                && start.cast::<u8>().add(size) == succ.as_ptr().cast()
            {
                size += (*succ.as_ptr()).size;
                next = next_of(succ.as_ptr());
                self.blocks -= 1;
            }
            if let Some(prev) = previous {
                let ptr = prev.as_ptr();
                if ptr.cast::<u8>().add((*ptr).size) == start.cast() {
                    (*ptr).size += size;
                    set_next_of(ptr, next);
                    self.blocks -= 1;
                    return;
                }
            }
            (*start).size = size;
            set_next_of(start, next);
            self.link(previous, Some(NonNull::new_unchecked(start)));
        }
    }

    /// Return the allocation, including any padding absorbed at either end.
    pub(super) unsafe fn deallocate(&mut self, ptr: *mut u8) {
        // SAFETY: the caller holds this live aligned allocation exclusively.
        unsafe {
            let header = ptr.cast::<BlockHeader>().sub(1);
            let tagged = (*header).size;
            let words = tagged & PREFIX;
            self.put(
                header.sub(words),
                (tagged & !PREFIX) + words * BLOCK_OVERHEAD,
            );
        }
    }

    /// Return true if the existing pointer satisfies the new size. On
    /// failure leave the block, padding and free list completely untouched.
    pub(super) unsafe fn resize(&mut self, ptr: *mut u8, size: usize) -> bool {
        let Some(needed) = span(size) else {
            return false;
        };
        // SAFETY: ptr is the start of the caller's live allocation.
        let header = unsafe { ptr.cast::<BlockHeader>().sub(1) };
        let tagged = unsafe { (*header).size };
        let current = tagged & !PREFIX;
        let prefix = tagged & PREFIX;
        if needed <= current {
            if current - needed >= MIN_BLOCK_SIZE {
                // SAFETY: the returned tail is aligned, in-bounds and disjoint.
                unsafe {
                    (*header).size = needed | prefix;
                    self.put(header.cast::<u8>().add(needed).cast(), current - needed);
                }
            }
            return true;
        }

        // SAFETY: the old extent includes any absorbed suffix.
        let end = unsafe { header.cast::<u8>().add(current).cast::<BlockHeader>() };
        let mut previous = None;
        let mut cursor = self.head;
        while let Some(node) = cursor {
            let block = node.as_ptr();
            if block > end {
                break;
            }
            // SAFETY: the current free node and its link are initialized.
            let next = unsafe { next_of(block) };
            if block == end {
                let extra = needed - current;
                let free = unsafe { (*block).size };
                if free < extra {
                    return false;
                }
                let mut used = extra;
                // SAFETY: next has been saved. A new free node may overlap
                // the old link if the allocation grows by only one word.
                unsafe {
                    if free - extra >= MIN_BLOCK_SIZE {
                        let tail = end.cast::<u8>().add(extra).cast::<BlockHeader>();
                        (*tail).size = free - extra;
                        set_next_of(tail, next);
                        self.link(previous, Some(NonNull::new_unchecked(tail)));
                    } else {
                        used = free;
                        self.link(previous, next);
                        self.blocks -= 1;
                    }
                    (*header).size = (current + used) | prefix;
                }
                self.bytes -= used;
                return true;
            }
            previous = cursor;
            cursor = next;
        }
        false
    }
}
