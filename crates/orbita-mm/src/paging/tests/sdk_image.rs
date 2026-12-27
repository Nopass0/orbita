use super::{Counted, cow_fixture, vec};
use crate::paging::{
    ADDR_MASK, PAGE_SIZE_2M, PRESENT, PageTableMapper, Phys, USER, UserSpaceLayout, Virt, WRITABLE,
    cow::CowRegion, image::map_image,
};
use crate::{
    MemoryRegion, MemoryRegionKind, PAGE_SIZE, PageFrame, PersistentFrameAllocator, PhysAddr,
};
use core::cell::Cell;
use spin::Mutex;

#[derive(Clone)]
#[repr(C, align(4096))]
struct Page([u8; PAGE_SIZE]);

fn ram(pages: &mut [Page]) -> MemoryRegion {
    MemoryRegion {
        start: PhysAddr(pages.as_mut_ptr() as u64),
        len_bytes: core::mem::size_of_val(pages) as u64,
        kind: MemoryRegionKind::Usable,
    }
}

fn pool(regions: &[MemoryRegion]) -> Mutex<Option<PersistentFrameAllocator>> {
    Mutex::new(Some(PersistentFrameAllocator::new(regions, 0, 0)))
}

fn layout(pages: usize) -> UserSpaceLayout {
    UserSpaceLayout {
        base: 0x1000_0000,
        size: (pages * PAGE_SIZE) as u64,
    }
}

#[test]
fn private_image_fills_all_4096_pages_before_entry_with_bounded_table_access() {
    const PAGES: usize = 4096;
    let mut dirty = vec![Page([0xa5; PAGE_SIZE]); PAGES + 2];
    let region = ram(&mut dirty[1..=PAGES]);
    let frames = pool(&[region]);
    let (tables, _, source) = cow_fixture(32);
    let before = tables.next;
    let mut counted = Counted(tables, Cell::new(0), 0);
    let user = layout(PAGES);
    let data = vec![0x6a; 512 * PAGE_SIZE + 31];
    let parts: &[(usize, &[u8])] = &[
        (0, b"entry"),
        (64 * PAGE_SIZE - 3, &data),
        (576 * PAGE_SIZE + 41, b"shared"),
        (14 * 1024 * 1024 - 1, b"x"),
    ];
    let root = map_image(&frames, &mut counted, source, user, parts).unwrap();
    assert_eq!(counted.0.next - before, 11);
    assert!(counted.1.get() <= 50);
    assert!(counted.2 <= 64);
    let mut expected = vec![0; PAGES * PAGE_SIZE];
    for &(at, bytes) in parts {
        expected[at..at + bytes.len()].copy_from_slice(bytes);
    }
    let map = PageTableMapper::new(root);
    for (i, bytes) in expected.chunks_exact(PAGE_SIZE).enumerate() {
        let offset = (i * PAGE_SIZE) as u64;
        let (phys, flags) = map.translate(&counted.0, Virt(user.base + offset)).unwrap();
        assert_eq!(phys, Phys(region.start.0 + offset));
        assert_eq!(flags & !ADDR_MASK, PRESENT | WRITABLE | USER);
        assert_eq!(dirty[i + 1].0, bytes);
    }
    let original = PageTableMapper::new(source);
    assert_eq!(
        original.translate(&counted.0, Virt(user.base)).unwrap().0,
        Phys(user.base)
    );
    assert_eq!(dirty[0].0, [0xa5; PAGE_SIZE]);
    assert_eq!(dirty[PAGES + 1].0, [0xa5; PAGE_SIZE]);

    // The usual scheduler teardown still owns every leaf. A fork keeps
    // them alive until the last root exits, then returns each exactly once.
    let mut cow = CowRegion::new(user).unwrap();
    let child = cow.fork(&mut counted.0, root).unwrap();
    assert_eq!(cow.pending_copies(), PAGES);
    cow.release(&mut counted.0, root, |_| panic!("still shared"));
    cow.release(&mut counted.0, child, |at| {
        let frame = PageFrame {
            start: PhysAddr(at),
        };
        assert!(frames.lock().as_mut().unwrap().free_frame(frame));
    });
    assert_eq!(frames.lock().as_ref().unwrap().stats(), (PAGES as u64, 0));

    // Exhaust table memory after seven complete leaf tables. Even the
    // leaves already referenced by the inactive root must be returned.
    let (mut short, _, original) = cow_fixture(14);
    assert!(map_image(&frames, &mut short, original, user, parts).is_none());
    assert_eq!(short.next, 14);
    assert_eq!(frames.lock().as_ref().unwrap().stats(), (PAGES as u64, 0));
}

#[test]
fn shared_unaligned_and_reverse_order_pages_zero_every_gap_and_tail() {
    let mut dirty = vec![Page([0xa5; PAGE_SIZE]); 7];
    let regions = [
        ram(&mut dirty[4..6]),
        ram(&mut dirty[1..2]),
        ram(&mut dirty[..1]),
    ];
    let frames = pool(&regions);
    let (mut tables, _, source) = cow_fixture(12);
    let mut input = vec![0; PAGE_SIZE * 2 + 19];
    for (index, byte) in input.iter_mut().enumerate() {
        *byte = (index % 241) as u8;
    }
    let parts: &[(usize, &[u8])] = &[
        (3, b"abc"),
        (6, b"def"),
        (10, &[]),
        (PAGE_SIZE - 2, &input),
        (3 * PAGE_SIZE + 37, b"last"),
        (4 * PAGE_SIZE, &[]),
    ];
    let root = map_image(&frames, &mut tables, source, layout(4), parts).unwrap();
    let mut expected = vec![0; 4 * PAGE_SIZE];
    for &(at, bytes) in parts {
        expected[at..at + bytes.len()].copy_from_slice(bytes);
    }
    let map = PageTableMapper::new(root);
    for (i, physical) in [4, 5, 1, 0].into_iter().enumerate() {
        let offset = i * PAGE_SIZE;
        let virt = Virt(layout(4).base + offset as u64);
        let address = dirty[physical].0.as_ptr() as u64;
        assert_eq!(map.translate(&tables, virt).unwrap().0, Phys(address));
        assert_eq!(dirty[physical].0, expected[offset..offset + PAGE_SIZE]);
    }
    for i in [2, 3, 6] {
        assert_eq!(dirty[i].0, [0xa5; PAGE_SIZE]);
    }
}

#[test]
fn short_second_batch_and_table_failure_release_only_the_unpublished_pages() {
    let mut dirty = vec![Page([0xa5; PAGE_SIZE]); 68];
    let frames = pool(&[ram(&mut dirty[..66])]);
    let live = frames.lock().as_mut().unwrap().allocate_frame().unwrap();
    dirty[0].0.fill(0x33);
    let (mut tables, _, source) = cow_fixture(12);
    let before = tables.next;
    let data = vec![0x93; 66 * PAGE_SIZE];
    assert!(map_image(&frames, &mut tables, source, layout(66), &[(0, &data)]).is_none());
    assert_eq!(tables.next, before);
    assert_eq!(frames.lock().as_ref().unwrap().stats(), (65, 1));
    assert_eq!(dirty[65].0, [0x93; PAGE_SIZE]);
    assert_eq!(dirty[66].0, [0xa5; PAGE_SIZE]);

    // The new root receives the three upper levels but no leaf table.
    let (mut short, _, original) = cow_fixture(7);
    assert!(map_image(&frames, &mut short, original, layout(65), &[(7, b"old")]).is_none());
    assert_eq!(frames.lock().as_ref().unwrap().stats(), (65, 1));
    let parent = PageTableMapper::new(original);
    assert_eq!(
        parent.translate(&short, Virt(layout(65).base)).unwrap().0,
        Phys(layout(65).base)
    );
    // An immediate retry must own all 65 pages and see none of the old data.
    assert!(map_image(&frames, &mut tables, source, layout(65), &[]).is_some());
    assert_eq!(frames.lock().as_ref().unwrap().stats(), (0, 66));
    for page in &dirty[1..66] {
        assert_eq!(page.0, [0; PAGE_SIZE]);
    }
    assert_eq!(dirty[0].0, [0x33; PAGE_SIZE]);
    assert!(frames.lock().as_mut().unwrap().free_frame(live));
}

#[test]
fn invalid_image_geometry_or_offsets_never_touch_the_allocator() {
    let mut dirty = vec![Page([0xa5; PAGE_SIZE]); 2];
    let frames = pool(&[ram(&mut dirty)]);
    let (mut tables, _, source) = cow_fixture(12);
    let before = tables.next;
    let cases: &[&[(usize, &[u8])]] = &[
        &[(0, b"xy"), (1, b"z")],
        &[(8, b"x"), (1, b"y")],
        &[(0, b"x"), (usize::MAX, b"y")],
        &[(PAGE_SIZE * 2 - 1, b"xy")],
        &[(PAGE_SIZE * 2 + 1, b"")],
    ];
    for &parts in cases {
        assert!(map_image(&frames, &mut tables, source, layout(2), parts).is_none());
    }
    for (base, size) in [
        (0, PAGE_SIZE_2M),
        (1, PAGE_SIZE_2M),
        (PAGE_SIZE_2M, 0),
        (PAGE_SIZE_2M, 1),
        (1 << 30, PAGE_SIZE_2M),
        (u64::MAX - PAGE_SIZE_2M + 1, PAGE_SIZE_2M),
    ] {
        let invalid = UserSpaceLayout { base, size };
        assert!(map_image(&frames, &mut tables, source, invalid, &[]).is_none());
    }
    assert_eq!(tables.next, before);
    let guard = frames.lock();
    assert_eq!(guard.as_ref().unwrap().cursor(), (0, 0));
    assert_eq!(guard.as_ref().unwrap().stats(), (0, 0));
    assert!(dirty.iter().all(|p| p.0.iter().all(|&b| b == 0xa5)));
}
