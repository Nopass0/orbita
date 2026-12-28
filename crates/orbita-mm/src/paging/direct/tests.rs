use super::*;
use crate::paging::{NO_EXEC, alloc::vec, arena, sparse};
use crate::{MemoryRegion, MemoryRegionKind};
use core::cell::Cell;

mod large;
mod reader;

const LAYOUT: UserSpaceLayout = UserSpaceLayout {
    base: 0x1000_0000,
    size: 8 * PAGE_SIZE_2M,
};

#[derive(Clone, PartialEq, Eq)]
#[repr(C, align(4096))]
struct Page([u64; ENTRIES]);

fn region(pages: &mut [Page]) -> MemoryRegion {
    MemoryRegion {
        start: PhysAddr(pages.as_mut_ptr() as u64),
        len_bytes: core::mem::size_of_val(pages) as u64,
        kind: MemoryRegionKind::Usable,
    }
}

struct Source(Vec<Page>, Cell<usize>);

impl FrameMemory for Source {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("direct tables must come from the pool")
    }
    fn frame_mut(&mut self, _: u64) -> Option<&mut [u64; ENTRIES]> {
        panic!("source must stay read-only")
    }
    fn frame(&self, at: u64) -> Option<&[u64; ENTRIES]> {
        self.1.set(self.1.get() + 1);
        let offset = at.checked_sub(self.0.as_ptr() as u64)?;
        Some(&self.0.get(offset as usize / PAGE_SIZE)?.0)
    }
}

fn source() -> (Source, u64) {
    let mut pages = vec![Page([0; ENTRIES]); 3];
    let root = pages.as_ptr() as u64;
    pages[0].0[0] = (root + PAGE_SIZE as u64) | LINK;
    pages[1].0[0] = (root + 2 * PAGE_SIZE as u64) | LINK;
    let private = 0x1000 | LINK | (1 << 9);
    pages[0].0[arena::SLOT] = private;
    pages[0].0[sparse::SLOTS.start] = private;
    pages[0].0[sparse::SLOTS.start + 1] = 0x2000 | PRESENT | NO_EXEC;
    pages[1].0[ENTRIES - 1] = 0x3000 | PRESENT;
    pages[2].0[1] = private;
    pages[2].0[128..136].fill(0x4000 | LINK);
    (Source(pages, Cell::new(0)), root)
}

#[test]
fn direct_batch_preserves_order_filters_all_levels_and_owns_only_eleven_tables() {
    let (source, root) = source();
    let before = source.0.clone();
    let mut ram = vec![Page([u64::MAX; ENTRIES]); 13];
    let regions = [
        region(&mut ram[9..12]),
        region(&mut ram[4..9]),
        region(&mut ram[3..4]),
        region(&mut ram[1..3]),
    ];
    let pool = Mutex::new(Some(PersistentFrameAllocator::new(&regions, 0, 0)));
    let mut tables = Vec::new();
    let child = map_direct_with(&pool, &source, root, LAYOUT, &mut tables).unwrap();
    let order: [usize; 11] = [9, 10, 11, 4, 5, 6, 7, 8, 3, 1, 2];
    assert_eq!(tables, order.map(|i| ram[i].0.as_ptr() as u64));
    assert_eq!(child, tables[0]);
    assert_eq!(source.1.get(), 3);
    assert!(source.0 == before);
    let mut expected = before;
    expected[0].0[0] = tables[1] | LINK;
    expected[0].0[arena::SLOT] = 0;
    expected[0].0[sparse::SLOTS.start] = 0;
    expected[1].0[0] = tables[2] | LINK;
    expected[2].0[1] = PAGE_SIZE_2M | PRESENT | WRITABLE | HUGE;
    for (index, &physical) in order[3..].iter().enumerate() {
        expected[2].0[128 + index] = tables[3 + index] | LINK;
        for (i, &entry) in ram[physical].0.iter().enumerate() {
            let address = LAYOUT.base + ((index * ENTRIES + i) * PAGE_SIZE) as u64;
            assert_eq!(entry, address | PRESENT | WRITABLE);
        }
    }
    assert!(ram[9..12] == expected[..]);
    assert_eq!(ram[0].0, [u64::MAX; ENTRIES]);
    assert_eq!(ram[12].0, [u64::MAX; ENTRIES]);
    let mut guard = pool.lock();
    let pool = guard.as_mut().unwrap();
    assert_eq!(pool.stats(), (0, 11));
    for at in tables {
        assert!(pool.free_frame(PageFrame {
            start: PhysAddr(at)
        }));
    }
    assert_eq!(pool.stats(), (11, 0));
}

#[test]
fn direct_short_batches_return_every_prefix_and_leave_live_frames_untouched() {
    let (source, root) = source();
    for available in 0..11 {
        let mut ram = vec![Page([u64::MAX; ENTRIES]); 1 + available];
        let mut pool = PersistentFrameAllocator::new(&[region(&mut ram)], 0, 0);
        let live = pool.allocate_frame().unwrap();
        ram[0].0.fill(7);
        let frames = Mutex::new(Some(pool));
        let mut tables = Vec::new();
        assert_eq!(
            map_direct_with(&frames, &source, root, LAYOUT, &mut tables),
            None
        );
        assert!(tables.is_empty());
        let mut guard = frames.lock();
        let pool = guard.as_mut().unwrap();
        assert_eq!(pool.stats(), (available as u64, 1));
        assert_eq!(pool.allocate_batch(&mut [0; 11]), available);
        assert!(ram[1..].iter().all(|p| p.0 == [0; ENTRIES]));
        assert_eq!(ram[0].0, [7; ENTRIES]);
        assert!(pool.free_frame(live));
    }
}

#[test]
fn direct_rejects_bad_links_before_allocation_and_rolls_back_a_complete_aliasing_batch() {
    let (mut source, root) = source();
    let mut ram = vec![Page([u64::MAX; ENTRIES]); 10];
    // Simulate an invalid pool descriptor that would issue the source PD last.
    let regions = [region(&mut ram), region(&mut source.0[2..])];
    let pool = Mutex::new(Some(PersistentFrameAllocator::new(&regions, 0, 0)));
    let mut tables = Vec::new();
    let link = source.0[1].0[0];
    for invalid in [
        0,
        link | HUGE,
        link & !PRESENT,
        link & !USER,
        link & !WRITABLE,
        root | LINK,
        (root + PAGE_SIZE as u64) | LINK,
        (root + 3 * PAGE_SIZE as u64) | LINK,
    ] {
        source.0[1].0[0] = invalid;
        assert_eq!(
            map_direct_with(&pool, &source, root, LAYOUT, &mut tables),
            None
        );
        assert_eq!(pool.lock().as_ref().unwrap().cursor(), (0, 0));
        assert!(tables.is_empty());
    }
    source.0[1].0[0] = link;
    let before = source.0.clone();
    assert_eq!(
        map_direct_with(&pool, &source, root, LAYOUT, &mut tables),
        None
    );
    assert!(tables.is_empty());
    assert!(source.0 == before);
    assert!(ram.iter().all(|p| p.0 == [u64::MAX; ENTRIES]));
    assert_eq!(pool.lock().as_ref().unwrap().stats(), (11, 0));
}
