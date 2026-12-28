use super::super::{
    Aliases, BASE, HUGE, LIMIT, PAGE, Protection, SLOTS, TABLE, commit, detach, index, leaf, range,
    required,
};
use super::*;
use crate::paging::alloc::vec;
use crate::{MemoryRegion, MemoryRegionKind};

#[derive(Clone, PartialEq, Eq)]
#[repr(C, align(4096))]
struct Page([u64; ENTRIES]);

struct Ram {
    pages: Vec<Page>,
    forbidden: Option<u64>,
    read_only: Option<u64>,
    writes: usize,
}

impl Ram {
    fn index(&self, frame: u64) -> usize {
        assert_ne!(self.forbidden, Some(frame), "followed an unowned link");
        ((frame - self.pages.as_ptr() as u64) / PAGE) as usize
    }
}

impl FrameMemory for Ram {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("copy must allocate from its persistent pool")
    }

    fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
        Some(&self.pages.get(self.index(frame))?.0)
    }

    fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
        if self.read_only == Some(frame) {
            return None;
        }
        self.writes += 1;
        let index = self.index(frame);
        Some(&mut self.pages.get_mut(index)?.0)
    }
}

fn fixture(count: usize) -> (Pool, Ram, u64, u64) {
    let mut pages = vec![Page([0xa5; ENTRIES]); count];
    let region = MemoryRegion {
        start: PhysAddr(pages.as_mut_ptr() as u64),
        len_bytes: count as u64 * PAGE,
        kind: MemoryRegionKind::Usable,
    };
    let mut pool = PersistentFrameAllocator::new(&[region], 0, 0);
    let mut roots = [0; 2];
    assert_eq!(pool.allocate_batch(&mut roots), 2);
    let ram = Ram {
        pages,
        forbidden: None,
        read_only: None,
        writes: 0,
    };
    (Mutex::new(Some(pool)), ram, roots[0], roots[1])
}

fn map(pool: &Pool, ram: &mut Ram, root: u64, at: u64, len: u64) {
    let n = required(ram, root, at, len).unwrap();
    let mut frames = vec![0; n];
    assert_eq!(pool.lock().as_mut().unwrap().allocate_batch(&mut frames), n);
    commit(ram, root, at, len, Protection::isolated(3), &frames).unwrap();
}

fn release(pool: &Pool, address: u64) {
    let frame = PageFrame {
        start: PhysAddr(address),
    };
    assert!(pool.lock().as_mut().unwrap().free_frame(frame));
}

#[test]
fn fork_copies_private_bytes_and_only_inherited_rights_across_every_boundary() {
    const ACCESSED_DIRTY: u64 = (1 << 5) | (1 << 6);
    for (edge, split, tables) in [
        (BASE + LIMIT, 511, 4),
        (BASE + (1 << 30), 1, 5),
        (BASE + (1 << 39), 173, 6),
    ] {
        let start = edge - split * PAGE;
        let count = ENTRIES + tables;
        let (pool, mut ram, active, parked) = fixture(2 + count * 2);
        map(&pool, &mut ram, active, start, LIMIT);
        for (i, at) in range(start, LIMIT).unwrap().enumerate() {
            let (pt, old) = leaf(&ram, active, at).unwrap();
            let data = old & ADDR_MASK;
            ram.frame_mut(data).unwrap().fill(at);
            let flags = Protection::isolated([0, 1, 3, 5][i % 4]).flags().unwrap();
            ram.frame_mut(pt).unwrap()[index(at, 12)] = data | flags | ACCESSED_DIRTY;
        }
        // Two source leaves share bytes but must yield independent copies.
        // The released dirty page will be reused as a zeroed parent table.
        let mut refs = Aliases::default();
        let old = refs
            .share(&mut ram, active, active, start, start + PAGE, PAGE)
            .unwrap();
        release(&pool, old[0]);
        ram.writes = 0;
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, start, LIMIT, count),
            Some(count)
        );
        assert!(ram.writes < 40, "per-page writes through FrameMemory");
        for at in range(start, LIMIT).unwrap() {
            let src = leaf(&ram, active, at).unwrap().1;
            let dst = leaf(&ram, parked, at).unwrap().1;
            assert_ne!(src & ADDR_MASK, dst & ADDR_MASK);
            assert_eq!(src & ACCESSED_DIRTY, ACCESSED_DIRTY);
            assert_eq!(src & !(ADDR_MASK | ACCESSED_DIRTY), dst & !ADDR_MASK);
            assert_eq!(ram.frame(src & ADDR_MASK), ram.frame(dst & ADDR_MASK));
        }
        let first = leaf(&ram, parked, start).unwrap().1 & ADDR_MASK;
        let next = leaf(&ram, parked, start + PAGE).unwrap().1 & ADDR_MASK;
        let source = leaf(&ram, active, start).unwrap().1 & ADDR_MASK;
        ram.frame_mut(first).unwrap()[ENTRIES - 1] = 7;
        for id in [next, source] {
            assert_eq!(ram.frame(id).unwrap()[ENTRIES - 1], start);
        }
        for root in [parked, active] {
            detach(&mut ram, root).release(&ram, |f| {
                if refs.release(f) {
                    release(&pool, f);
                }
            });
        }
        assert_eq!(refs.extra(), 0);
        assert_eq!(pool.lock().as_ref().unwrap().stats().1, 2);
    }
}

#[test]
fn short_table_or_data_batches_return_the_exact_unpublished_prefix() {
    let at = BASE + (1 << 39) - 3 * PAGE;
    let len = 70 * PAGE;
    // [3 tables, 3 leaves, 3 tables, 64 leaves, 3 leaves].
    for available in [0, 1, 3, 5, 6, 7, 8, 9, 10, 72, 73, 75] {
        let (pool, mut ram, active, parked) = fixture(2 + 76 + available);
        map(&pool, &mut ram, active, at, len);
        let before = ram.pages[..78].to_vec();
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, at, len, 76),
            None
        );
        assert!(ram.pages[..78] == before);
        let mut guard = pool.lock();
        let p = guard.as_mut().unwrap();
        assert_eq!(p.stats(), (available as u64, 78));
        assert_eq!(p.available(), available as u64);
        let mut recycled = vec![0; available];
        assert_eq!(p.allocate_batch(&mut recycled), available);
        assert!(ram.pages[78..].iter().all(|page| page.0 == [0; ENTRIES]));
    }
}

#[test]
fn malformed_or_unowned_tail_and_destination_conflicts_precede_allocation() {
    let (pool, mut ram, active, parked) = fixture(25);
    let at = BASE + LIMIT - PAGE;
    let end = at + PAGE;
    map(&pool, &mut ram, active, at, 2 * PAGE);
    let unissued = ram.pages[24].0.as_ptr() as u64;
    ram.forbidden = Some(unissued);
    let (table, entry) = leaf(&ram, active, end).unwrap();
    let cursor = pool.lock().as_ref().unwrap().cursor();
    for bad in [
        0,
        entry | HUGE,
        entry & !PRIVATE,
        entry & !PRESENT,
        unissued | PRIVATE | PRESENT,
    ] {
        ram.frame_mut(table).unwrap()[0] = bad;
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 6),
            None
        );
        assert_eq!(ram.frame(parked).unwrap()[SLOTS.start], 0);
        assert_eq!(pool.lock().as_ref().unwrap().cursor(), cursor);
    }
    ram.frame_mut(table).unwrap()[0] = entry;
    for root in [active, parked] {
        let old = ram.frame(root).unwrap()[SLOTS.start];
        ram.frame_mut(root).unwrap()[SLOTS.start] = unissued | TABLE;
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 6),
            None
        );
        ram.frame_mut(root).unwrap()[SLOTS.start] = old;
    }
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 5),
        None
    );
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, active, at, 2 * PAGE, 6),
        None
    );
    assert_eq!(pool.lock().as_ref().unwrap().cursor(), cursor);
    map(&pool, &mut ram, parked, end, PAGE);
    let saved = ram.pages.clone();
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 6),
        None
    );
    assert!(ram.pages == saved);
}

#[test]
fn existing_second_table_rejects_writes_before_the_first_run_is_published() {
    let (pool, mut ram, active, parked) = fixture(15);
    let at = BASE + LIMIT - PAGE;
    map(&pool, &mut ram, active, at, 2 * PAGE);
    map(&pool, &mut ram, parked, at + 2 * PAGE, PAGE);
    let (table, neighbour) = leaf(&ram, parked, at + 2 * PAGE).unwrap();
    ram.read_only = Some(table);
    let before = ram.pages[..12].to_vec();
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 3),
        None
    );
    assert!(ram.pages[..12] == before);
    assert_eq!(pool.lock().as_ref().unwrap().stats(), (2, 12));
    ram.read_only = None;
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 3),
        Some(3)
    );
    assert_eq!(leaf(&ram, parked, at + 2 * PAGE).unwrap().1, neighbour);
}
