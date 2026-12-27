//! Fragmentation and resize regressions against the real kernel allocator.
use super::*;

#[repr(align(4096))]
struct Backing([u8; 16 * PAGE_SIZE]);

fn exercise(run: impl FnOnce(&KernelAllocator, usize, usize)) {
    let mut backing = Backing([0; 16 * PAGE_SIZE]);
    let allocator = KernelAllocator::new();
    let ptr = NonNull::new(backing.0.as_mut_ptr()).unwrap();
    // SAFETY: this test owns the exclusive region until the callback exits.
    unsafe { allocator.init(ptr, backing.0.len()) }
    let base = ptr.as_ptr() as usize;
    run(&allocator, base, backing.0.len());
    check_list(&allocator, base, backing.0.len());
    let stats = allocator.stats();
    assert_eq!(stats.free_bytes, backing.0.len());
    assert_eq!(stats.free_blocks, 1);
}

/// Independently walk the actual links. Require all adjacent blocks to
/// coalesce, and check that constant-time statistics never drift.
fn check_list(allocator: &KernelAllocator, start: usize, len: usize) {
    let mut blocks = 0;
    let mut bytes = 0;
    let mut last_end = start - 1;
    let mut cursor = allocator.state.lock().free.head;
    while let Some(node) = cursor {
        let address = node.as_ptr() as usize;
        assert!(address > last_end && address <= start + len - MIN_BLOCK_SIZE);
        assert!(address.is_multiple_of(BLOCK_OVERHEAD));
        // SAFETY: the allocator is local and no other thread can change it.
        unsafe {
            let size = node.as_ref().size;
            assert!(size >= MIN_BLOCK_SIZE && size.is_multiple_of(BLOCK_OVERHEAD));
            last_end = address.checked_add(size).unwrap();
            assert!(last_end <= start + len);
            bytes += size;
            blocks += 1;
            cursor = next_of(node.as_ptr());
        }
    }
    let stats = allocator.stats();
    assert_eq!((stats.free_bytes, stats.free_blocks), (bytes, blocks));
}

#[test]
fn one_word_alignment_prefix_and_unsplittable_tail_both_return_to_heap() {
    exercise(|heap, base, len| {
        // The aligned user address leaves a one-word prefix before its
        // header. At the opposite end there is room for only one word.
        let align = BLOCK_OVERHEAD * 2;
        let size = len - align - BLOCK_OVERHEAD;
        let layout = Layout::from_size_align(size, align).unwrap();
        // SAFETY: the complete allocation is returned exactly once.
        unsafe {
            let p = heap.alloc(layout);
            assert_eq!(p as usize, base + align);
            assert_eq!(heap.stats().free_bytes, 0);
            p.write_bytes(0xb7, size);
            heap.dealloc(p, layout);
        }
    });
}

#[test]
fn growth_without_a_second_free_extent_and_shrink_preserve_the_prefix() {
    exercise(|heap, base, len| {
        let initial = Layout::from_size_align(len / 2, 16).unwrap();
        let new_len = len - 16;
        // SAFETY: use each returned pointer with its current layout.
        unsafe {
            let p = heap.alloc(initial);
            assert!(!p.is_null());
            p.write_bytes(0x61, initial.size());
            let big = heap.realloc(p, initial, new_len);
            assert_eq!(big, p);
            assert_eq!(heap.stats().free_bytes, 0);
            let current = Layout::from_size_align(new_len, 16).unwrap();
            let small = heap.realloc(big, current, 257);
            assert_eq!(small, p);
            assert!(heap.stats().free_bytes > len - 512);
            check_list(heap, base, len);
            assert!(
                core::slice::from_raw_parts(small, 257)
                    .iter()
                    .all(|b| *b == 0x61)
            );
            let small_layout = Layout::from_size_align(257, 16).unwrap();
            let failed = heap.realloc(small, small_layout, len);
            assert!(failed.is_null());
            assert_eq!(small.read(), 0x61);
            heap.dealloc(small, small_layout);
        }
    });
}

#[test]
fn mixed_alignment_resize_and_free_preserve_all_bytes_and_all_free_space() {
    exercise(|heap, base, len| {
        let mut live = [None; 67];
        let mut seed = 49u32;
        for i in 0..5000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed as usize >> 12) % live.len();
            let size = ((seed >> 3) as usize % 3840) + 1;
            let align = 1 << (seed % 13);
            let value = n as u8 + 1;
            // SAFETY: each slot owns a disjoint allocation or is empty.
            unsafe {
                let (p, layout) = if let Some((old, before)) = live[n].take() {
                    let before: Layout = before;
                    let old: *mut u8 = old;
                    assert!(
                        core::slice::from_raw_parts(old, before.size())
                            .iter()
                            .all(|b| *b == value)
                    );
                    if seed & 1 == 0 {
                        heap.dealloc(old, before);
                        continue;
                    }
                    let p = heap.realloc(old, before, size);
                    if p.is_null() {
                        live[n] = Some((old, before));
                        continue;
                    }
                    assert!(
                        core::slice::from_raw_parts(p, before.size().min(size))
                            .iter()
                            .all(|b| *b == value)
                    );
                    (p, Layout::from_size_align(size, before.align()).unwrap())
                } else {
                    let layout = Layout::from_size_align(size, align).unwrap();
                    (heap.alloc(layout), layout)
                };
                if !p.is_null() {
                    let address = p as usize;
                    assert!(address.is_multiple_of(layout.align()));
                    assert!(address >= base && address + size <= base + len);
                    p.write_bytes(value, size);
                    live[n] = Some((p, layout));
                }
            }
            if i % 7 == 0 {
                check_list(heap, base, len);
            }
        }
        for (p, layout) in live.into_iter().flatten() {
            // SAFETY: all still-owned slots are discarded exactly once.
            unsafe { heap.dealloc(p, layout) };
        }
    });
}

#[test]
fn growing_by_one_word_preserves_the_next_free_link_and_block_accounting() {
    exercise(|heap, base, len| {
        let start = Layout::from_size_align(32, 16).unwrap();
        let other = Layout::from_size_align(120, 8).unwrap();
        let large = Layout::from_size_align(len / 2, 8).unwrap();
        // SAFETY: all blocks belong to this allocator and remain disjoint.
        unsafe {
            let p = heap.alloc(start);
            let hole = heap.alloc(other);
            let fence = heap.alloc(other);
            assert!(!p.is_null() && !hole.is_null() && !fence.is_null());
            heap.dealloc(hole, other);
            let old = heap.stats();
            assert_eq!(old.free_blocks, 2);
            let larger = Layout::from_size_align(start.size() + BLOCK_OVERHEAD, 16).unwrap();
            let grown = heap.realloc(p, start, larger.size());
            assert_eq!(grown, p);
            grown.write_bytes(1, larger.size());
            check_list(heap, base, len);
            assert_eq!(heap.stats().free_bytes, old.free_bytes - BLOCK_OVERHEAD);
            let next = heap.alloc(large);
            assert!(!next.is_null() && next > fence);
            heap.dealloc(next, large);
            heap.dealloc(fence, other);
            heap.dealloc(grown, larger);
        }
    });
}

#[test]
fn oversized_requests_leave_all_blocks_unchanged() {
    exercise(|heap, base, len| {
        for layout in [
            Layout::from_size_align(isize::MAX as usize, 1).unwrap(),
            Layout::from_size_align(len, 1).unwrap(),
            Layout::from_size_align(len, PAGE_SIZE).unwrap(),
        ] {
            // SAFETY: these are valid nonzero layouts, all larger than the usable region.
            assert!(unsafe { heap.alloc(layout) }.is_null());
            check_list(heap, base, len);
        }
    });
}

#[test]
fn allocation_statistics_remain_consistent_across_contending_threads() {
    extern crate std;
    exercise(|heap, _, _| {
        std::thread::scope(|scope| {
            for id in 1..=4 {
                scope.spawn(move || {
                    for round in 1..=1024 {
                        let layout =
                            Layout::from_size_align(17 * id + round % 96, 1 << (round % 9))
                                .unwrap();
                        // SAFETY: each thread owns just the returned block.
                        unsafe {
                            let p = heap.alloc(layout);
                            assert!(!p.is_null());
                            p.write_bytes(id as u8, layout.size());
                            let bigger =
                                Layout::from_size_align(layout.size() + 55, layout.align())
                                    .unwrap();
                            let q = heap.realloc(p, layout, bigger.size());
                            assert!(!q.is_null());
                            assert!(
                                core::slice::from_raw_parts(q, layout.size())
                                    .iter()
                                    .all(|v| *v == id as u8)
                            );
                            heap.dealloc(q, bigger);
                        }
                    }
                });
            }
        });
    });
}
