//! Exercise the exact kernel scratch implementation without a private CR3.
#[path = "../../orbita-kernel/src/scheduler/heap/console_buffers.rs"]
mod console_buffers;

use console_buffers::Stats;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Meter;
thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every request and deallocation is forwarded, unmodified, to
// System. The thread-local counter is initialized without an allocation.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.with(|value| value.set(value.get() + 1));
        // SAFETY: the caller supplied a valid layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: ptr and layout came from the same system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static HEAP: Meter = Meter;

fn calls() -> usize {
    CALLS.with(Cell::get)
}

#[test]
fn isolated_reader_and_command_count_real_allocations_separately() {
    for small in [false, true] {
        let mut reader = Stats::new(small);
        let mut client = Stats::new(small);
        let before = calls();
        reader.addresses(4, 3, |_| Some(())).unwrap();
        reader.addresses(3, 1, |_| Some(())).unwrap();
        let cut = calls();
        client.addresses(1, 1, |_| Some(())).unwrap();
        client
            .image(
                4,
                |i| Some([i; 6]),
                |items| {
                    assert_eq!(items, &[[0; 6], [1; 6], [2; 6], [3; 6]]);
                    Some(())
                },
            )
            .unwrap();
        client.addresses(11, 3, |_| Some(())).unwrap();
        let after = calls();
        assert_eq!(cut - before, if small { 0 } else { 2 });
        assert_eq!(after - cut, if small { 0 } else { 3 });
        assert_eq!(
            reader.to_string(),
            if small {
                "frames=7 tables=4 spans=0 inline=2 heap=0"
            } else {
                "frames=7 tables=4 spans=0 inline=0 heap=2"
            }
        );
        assert_eq!(
            client.to_string(),
            if small {
                "frames=12 tables=4 spans=4 inline=3 heap=0"
            } else {
                "frames=12 tables=4 spans=4 inline=0 heap=3"
            }
        );
    }
}

#[test]
fn inline_boundary_and_full_table_keep_every_address_without_reuse() {
    for small in [true, false] {
        for count in [1, 15, 16, 17, 512, 513, 515] {
            let mut stats = Stats::new(small);
            for _ in 0..2 {
                let before = calls();
                stats
                    .addresses(count, 1, |slots| {
                        assert_eq!(slots.len(), count);
                        assert!(slots.iter().all(|n| *n == 0));
                        slots.fill(u64::MAX);
                        Some(())
                    })
                    .unwrap();
                assert_eq!(calls() - before, usize::from(!small || count > 16));
            }
        }
    }
}

#[test]
fn large_images_validate_each_descriptor_exactly_once_before_publish() {
    for small in [true, false] {
        for count in [1, 7, 8, 9, 511, 512] {
            let mut stats = Stats::new(small);
            let initialized = Cell::new(0);
            let before = calls();
            let end = stats.image(
                count,
                |i| {
                    assert_eq!(initialized.replace(i + 1), i);
                    Some([i; 6])
                },
                |items| {
                    assert_eq!(initialized.get(), count);
                    assert_eq!(items.len(), count);
                    for (i, item) in items.iter().enumerate() {
                        assert_eq!(*item, [i; 6]);
                    }
                    items.last().copied()
                },
            );
            assert_eq!(end, Some([count - 1; 6]));
            assert_eq!(calls() - before, usize::from(!small || count > 8));
        }
    }
}

#[test]
fn invalid_extents_and_late_rejections_never_publish_or_retry() {
    for small in [true, false] {
        let mut stats = Stats::new(small);
        for (count, tables) in [(0, 0), (1, 2), (usize::MAX, 3)] {
            assert!(stats.addresses(count, tables, |_| panic!()).is_none());
        }
        for count in [0, 1, 8, 9, 512, usize::MAX] {
            let result: Option<()> =
                stats.image(count, |i| (i + 1 < count).then_some(i), |_| panic!());
            assert!(result.is_none());
        }
        for count in [1, 17] {
            let mut attempts = 0;
            assert!(
                stats
                    .addresses(count, 1, |_| {
                        attempts += 1;
                        None
                    })
                    .is_none()
            );
            assert_eq!(attempts, 1);
        }
    }
}

#[path = "../../orbita-kernel/src/scheduler/heap/frame_slots.rs"]
mod frame_slots;

#[test]
fn small_image_groups_include_table_frames_without_a_heap_allocation() {
    for count in [0, 1, 3, 16, 17, 18, 19, 32, 33, 34, 35, 36, 512, 515] {
        for expected in [None, Some(())] {
            let before = calls();
            let mut attempts = 0;
            let got = frame_slots::with(count, |slots| {
                attempts += 1;
                assert_eq!(slots.len(), count);
                assert!(slots.iter().all(|&address| address == 0));
                slots.fill(u64::MAX);
                std::hint::black_box(slots);
                expected
            });
            assert_eq!(attempts, 1);
            assert_eq!(got, expected);
            assert_eq!(calls() - before, usize::from(count > 35));
        }
    }
    assert_eq!(frame_slots::with(usize::MAX, |_| panic!()), None);
}

#[test]
fn nested_groups_keep_disjoint_addresses_and_propagate_late_failure() {
    for outer in [19, 36] {
        for inner in [35, 515] {
            let mut entered = 0;
            let result = frame_slots::with(outer, |parent| {
                parent.fill(1);
                let child = frame_slots::with(inner, |slots| {
                    entered += 1;
                    assert!(slots.iter().all(|&v| v == 0));
                    slots.fill(2);
                    assert!(parent.iter().all(|&v| v == 1));
                    None
                });
                assert!(parent.iter().all(|&v| v == 1));
                child
            });
            assert_eq!(entered, 1);
            assert_eq!(result, None);
        }
    }
}
