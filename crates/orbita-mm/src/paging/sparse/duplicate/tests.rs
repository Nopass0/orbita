use super::super::{
    Aliases, BASE, HUGE, LIMIT, PAGE, PRESENT, PRIVATE, Protection, SLOTS, TABLE, commit, detach,
    index, leaf, range, required,
};
use super::*;
use crate::paging::alloc::vec;
use crate::{MemoryRegion, MemoryRegionKind};
use core::cell::Cell;

#[derive(Clone, PartialEq, Eq)]
#[repr(C, align(4096))]
struct Page([u64; ENTRIES]);

struct Ram {
    pages: Vec<Page>,
    forbidden: Option<u64>,
    unreadable: Option<u64>,
    reads_left: Cell<usize>,
    read_only: Option<u64>,
    reads: Cell<usize>,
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
        self.reads.set(self.reads.get() + 1);
        if self.unreadable == Some(frame) {
            self.reads_left.set(self.reads_left.get().checked_sub(1)?);
        }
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
        unreadable: None,
        reads_left: Cell::new(0),
        read_only: None,
        reads: Cell::new(0),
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
fn full_table_fork_checks_ownership_in_blocks_and_publishes_each_leaf_once() {
    let count = ENTRIES + LEVELS.len();
    let (pool, mut ram, active, parked) = fixture(2 + count * 2);
    map(&pool, &mut ram, active, BASE, LIMIT);
    let first = leaf(&ram, active, BASE).unwrap().1 & ADDR_MASK;
    let blocks_per_batch = |address: u64| {
        if (address / PAGE).is_multiple_of(BATCH as u64) {
            1
        } else {
            2
        }
    };
    let lookups = || {
        let guard = pool.lock();
        let ledger = &guard.as_ref().unwrap().ledger;
        (ledger.lookups, ledger.issue_lookups)
    };
    let (before, issued_before) = lookups();
    ram.reads.set(0);
    ram.writes = 0;
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, BASE, LIMIT, count),
        Some(count)
    );
    // Three fresh tables precede the copy in this contiguous pool.
    // Count actual issue lookups independently of source ownership checks.
    let (after, issued_after) = lookups();
    let issued = issued_after - issued_before;
    let copy = first + count as u64 * PAGE;
    assert_eq!(
        issued,
        LEVELS.len() + ENTRIES / BATCH * blocks_per_batch(copy)
    );
    // The parked root and three source links are separate checks.
    let ownership = after - before - issued - 4;
    assert_eq!(ownership, ENTRIES / BATCH * blocks_per_batch(first));
    // Validate and borrow every source page, validate every fresh page,
    // walk both roots and fetch the source table for each of three stages.
    assert_eq!(ram.reads.get(), 2 * ENTRIES + count + 4 + 3);
    assert_eq!(ram.writes, 2 * (LEVELS.len() + 1));
}

#[test]
fn recycled_interior_page_is_rejected_before_access_but_a_physical_gap_is_valid() {
    let pages = 2 * BATCH + 4;
    let count = pages + LEVELS.len();
    let (pool, mut ram, active, parked) = fixture(2 + count * 2);
    map(&pool, &mut ram, active, BASE, (pages + 1) as u64 * PAGE);
    let pt = leaf(&ram, active, BASE).unwrap().0;
    for i in 0..=pages {
        let frame = ram.frame(pt).unwrap()[i] & ADDR_MASK;
        ram.frame_mut(frame).unwrap().fill(i as u64);
    }
    let hole = BATCH + 17;
    let free = ram.frame(pt).unwrap()[hole] & ADDR_MASK;
    ram.forbidden = Some(free);
    let before = pool.lock().as_ref().unwrap().cursor();
    let len = pages as u64 * PAGE;
    // An invalid interior PTE still has a contiguous physical address.
    ram.frame_mut(pt).unwrap()[hole] |= HUGE;
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, BASE, len, count),
        None
    );
    ram.frame_mut(pt).unwrap()[hole] &= !HUGE;
    release(&pool, free);
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, BASE, len, count),
        None
    );
    assert_eq!(pool.lock().as_ref().unwrap().cursor(), before);
    assert_eq!(ram.frame(parked).unwrap()[SLOTS.start], 0);

    // Replace the stale mapping, leaving a gap between adjacent runs.
    // Also cross a batch boundary in reverse order. The released frame is
    // now available as a zeroed child table, never as a data source.
    let entries = ram.frame_mut(pt).unwrap();
    entries[hole] = entries[pages];
    entries[pages] = 0;
    entries[BATCH - 3..BATCH + 4].reverse();
    ram.forbidden = None;
    assert_eq!(
        duplicate_with(&pool, &mut ram, active, parked, BASE, len, count),
        Some(count)
    );
    for at in range(BASE, len).unwrap() {
        let source = leaf(&ram, active, at).unwrap().1 & ADDR_MASK;
        let target = leaf(&ram, parked, at).unwrap().1 & ADDR_MASK;
        assert_ne!(source, target);
        assert_eq!(ram.frame(source), ram.frame(target));
    }
    assert_eq!(
        pool.lock().as_ref().unwrap().stats(),
        (0, (2 + count * 2) as u64)
    );
}

#[test]
fn fork_keeps_rx_and_rw_nx_across_an_existing_and_a_new_leaf_table() {
    let at = BASE + LIMIT - PAGE;
    for rights in [[5, 3], [3, 5]] {
        let (pool, mut ram, active, parked) = fixture(15);
        map(&pool, &mut ram, active, at, 2 * PAGE);
        map(&pool, &mut ram, parked, at - PAGE, PAGE);
        let neighbour = leaf(&ram, parked, at - PAGE).unwrap();
        let flags = rights.map(|r| Protection::isolated(r).flags().unwrap());
        for (page, bits) in [at, at + PAGE].into_iter().zip(flags) {
            let (pt, old) = leaf(&ram, active, page).unwrap();
            ram.frame_mut(pt).unwrap()[index(page, 12)] = (old & ADDR_MASK) | bits;
        }
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 3),
            Some(3)
        );
        assert_eq!(leaf(&ram, parked, at - PAGE), Some(neighbour));
        let first = leaf(&ram, parked, at).unwrap();
        let second = leaf(&ram, parked, at + PAGE).unwrap();
        assert_eq!(first.0, neighbour.0);
        assert_ne!(second.0, first.0);
        assert_eq!([first.1 & !ADDR_MASK, second.1 & !ADDR_MASK], flags);
    }
}

#[test]
fn unreadable_source_fresh_frame_or_late_flags_leave_both_roots_intact() {
    let at = BASE + LIMIT - PAGE;
    for failure in 0..3 {
        let (pool, mut ram, active, parked) = fixture(14);
        map(&pool, &mut ram, active, at, 2 * PAGE);
        let (table, entry) = leaf(&ram, active, at + PAGE).unwrap();
        let before = ram.pages[..8].to_vec();
        let cursor = pool.lock().as_ref().unwrap().cursor();
        ram.unreadable = Some(match failure {
            0 => entry & ADDR_MASK,
            1 => ram.pages[13].0.as_ptr() as u64,
            _ => {
                // Allow validation and copying of the second run, then
                // fail after the first run already carries NX and rights.
                ram.reads_left.set(2);
                table
            }
        });
        assert_eq!(
            duplicate_with(&pool, &mut ram, active, parked, at, 2 * PAGE, 6),
            None
        );
        assert!(ram.pages[..8] == before);
        let guard = pool.lock();
        let p = guard.as_ref().unwrap();
        if failure == 0 {
            assert_eq!(p.cursor(), cursor);
        }
        assert_eq!(p.available(), 6);
        assert_eq!(p.stats(), (if failure == 0 { 0 } else { 6 }, 8));
    }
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

#[test]
fn eager_child_and_deferred_writers_fit_the_exact_remaining_pool() {
    use super::super::{executable, writable};

    let (pool, mut ram, parent, eager) = fixture(18);
    map(&pool, &mut ram, parent, BASE, 2 * PAGE);
    let mut lent = [0; 4];
    assert_eq!(pool.lock().as_mut().unwrap().allocate_batch(&mut lent), 4);
    let live = |p| pool.lock().as_mut().unwrap().ledger.owns(p);
    let free = || pool.lock().as_ref().unwrap().available() as usize;
    let mut a = Aliases::default();
    a.fork_private(
        &mut ram,
        parent,
        lent[0],
        BASE,
        2 * PAGE,
        &lent[1..],
        live,
    )
    .unwrap();

    let budget = free() - a.pending_writes();
    assert_eq!(budget, 5);
    assert_eq!(
        duplicate_with(&pool, &mut ram, parent, eager, BASE, 2 * PAGE, budget - 1),
        None
    );
    assert_eq!((free(), a.pending_writes()), (7, 2));
    assert_eq!(ram.frame(eager).unwrap()[SLOTS.start], 0);
    assert_eq!(
        duplicate_with(&pool, &mut ram, parent, eager, BASE, 2 * PAGE, budget),
        Some(5)
    );
    assert!(writable(&ram, eager, BASE, 2 * PAGE));
    assert!(!executable(&ram, eager, BASE));
    assert!(!writable(&ram, parent, BASE, 1));
    assert_eq!((free(), a.pending_writes()), (2, 2));

    for addr in [BASE, BASE + PAGE] {
        let allocate = || Some(pool.lock().as_mut()?.allocate_frame()?.start.0);
        assert_eq!(
            a.resolve_write(&mut ram, lent[0], addr, 7, live, allocate),
            Some(true)
        );
        assert_eq!(free(), a.pending_writes());
    }
    assert_eq!(free(), 0);
    for addr in [BASE, BASE + PAGE] {
        assert_eq!(
            a.resolve_write(&mut ram, parent, addr, 7, live, || panic!()),
            Some(false)
        );
    }
    assert!(writable(&ram, parent, BASE, 2 * PAGE));
    assert_eq!((a.extra(), a.pending_writes()), (0, 0));
}

#[test]
fn private_fork_owns_the_entire_source_in_bounded_batches() {
    let (pool, mut ram, active, parked) = fixture(2 + ENTRIES + 2 * LEVELS.len());
    map(&pool, &mut ram, active, BASE, LIMIT);
    let mut tables = [0; LEVELS.len()];
    let lookups = || pool.lock().as_ref().unwrap().ledger.lookups;
    assert_eq!(pool.lock().as_mut().unwrap().allocate_batch(&mut tables), LEVELS.len());
    let first = leaf(&ram, active, BASE).unwrap().1 & ADDR_MASK;
    let before = lookups();
    let mut aliases = Aliases::default();
    aliases
        .fork_from_pool(&pool, &mut ram, active, parked, BASE, LIMIT, &tables)
        .unwrap();
    // Two roots, three fresh destination tables, three source links.
    // Depending on alignment each batch covers one or two ledger words.
    let blocks = if (first / PAGE).is_multiple_of(BATCH as u64) { 1 } else { 2 };
    assert_eq!(lookups() - before, 8 + ENTRIES / BATCH * blocks);
    assert_eq!((aliases.extra(), aliases.pending_writes()), (ENTRIES, ENTRIES));
    for i in 0..ENTRIES {
        let at = BASE + i as u64 * PAGE;
        let entry = leaf(&ram, active, at).unwrap().1;
        assert_eq!(entry, leaf(&ram, parked, at).unwrap().1);
        assert_eq!(entry & ADDR_MASK, first + PAGE * i as u64);
        assert!(super::super::private::pending(entry));
    }
}

#[test]
fn private_fork_rejects_bad_or_recycled_late_leaves_before_access() {
    for bad in [0, BATCH - 1, BATCH, 2 * BATCH + 2] {
        let count = 2 * BATCH + 3;
        let len = count as u64 * PAGE;
        let (pool, mut ram, active, parked) = fixture(2 + count + 2 * LEVELS.len());
        map(&pool, &mut ram, active, BASE, len);
        let mut tables = [0; LEVELS.len()];
        assert_eq!(pool.lock().as_mut().unwrap().allocate_batch(&mut tables), LEVELS.len());
        let pt = leaf(&ram, active, BASE).unwrap().0;
        let frame = ram.frame(pt).unwrap()[bad] & ADDR_MASK;
        let mut aliases = Aliases::default();
        ram.forbidden = Some(frame);
        for corrupt in [true, false] {
            if corrupt {
                ram.frame_mut(pt).unwrap()[bad] |= HUGE;
            } else {
                ram.frame_mut(pt).unwrap()[bad] &= !HUGE;
                release(&pool, frame);
            }
            let before = ram.pages.clone();
            assert_eq!(
                aliases.fork_from_pool(&pool, &mut ram, active, parked, BASE, len, &tables),
                None
            );
            assert!(ram.pages == before);
            assert_eq!((aliases.extra(), aliases.pending_writes()), (0, 0));
        }
    }
}

#[test]
fn private_fork_keeps_the_order_of_fragmented_and_reversed_runs() {
    let (pool, mut ram, active, parked) = fixture(16);
    map(&pool, &mut ram, active, BASE, 8 * PAGE);
    let pt = leaf(&ram, active, BASE).unwrap().0;
    let src = *ram.frame(pt).unwrap();
    let order = [5, 6, 1, 0, 7, 2, 3, 4];
    for (i, physical) in order.into_iter().enumerate() {
        ram.frame_mut(pt).unwrap()[i] = src[physical];
    }
    let mut tables = [0; LEVELS.len()];
    assert_eq!(pool.lock().as_mut().unwrap().allocate_batch(&mut tables), LEVELS.len());
    let mut aliases = Aliases::default();
    aliases
        .fork_from_pool(&pool, &mut ram, active, parked, BASE, 8 * PAGE, &tables)
        .unwrap();
    for (i, physical) in order.into_iter().enumerate() {
        let at = BASE + i as u64 * PAGE;
        assert_eq!(leaf(&ram, parked, at).unwrap().1 & ADDR_MASK, src[physical] & ADDR_MASK);
    }
}
