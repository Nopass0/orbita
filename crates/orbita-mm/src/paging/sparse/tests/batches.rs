use super::*;
use core::cell::Cell;

struct Observed {
    ram: Ram,
    reads: Cell<usize>,
    writes: usize,
}

impl FrameMemory for Observed {
    fn alloc_frame(&mut self) -> Option<u64> {
        None
    }
    fn frame(&self, f: u64) -> Option<&[u64; ENTRIES]> {
        self.reads.set(self.reads.get() + 1);
        self.ram.frame(f)
    }
    fn frame_mut(&mut self, f: u64) -> Option<&mut [u64; ENTRIES]> {
        self.writes += 1;
        self.ram.frame_mut(f)
    }
}

#[test]
fn planned_commit_checks_each_existing_table_once_across_boundaries() {
    for edge in [BASE + LIMIT, BASE + (1 << 30), BASE + (1 << 39)] {
        let start = edge - 2 * PAGE;
        let mut ram = Ram(vec![[0; ENTRIES]; 13]);
        let rw = Protection::isolated(3);
        // Keep both leaf tables alive with a writable neighbour on each side.
        let count = required(&ram, 0, start - PAGE, 6 * PAGE).unwrap();
        let pool = frames(count as u64);
        commit(&mut ram, 0, start - PAGE, 6 * PAGE, rw, &pool).unwrap();
        let mut fresh = Vec::new();
        assert_eq!(
            unmap(&mut ram, 0, start, 4 * PAGE, |f| fresh.push(f)),
            Some(4)
        );
        let mut m = Observed {
            ram,
            reads: Cell::new(0),
            writes: 0,
        };
        let rx = Protection::isolated(5);
        let plan = prepare_commit(&mut m, 0, start, 4 * PAGE, rx).unwrap();
        assert_eq!(plan.frame_count(), fresh.len());
        plan.commit(&fresh).unwrap();
        // Three parents and one leaf table per run, plus each fresh frame.
        assert_eq!(m.reads.get(), 2 * 4 + fresh.len());
        for at in [start - PAGE, start + 4 * PAGE] {
            assert!(writable(&m, 0, at, PAGE));
            assert!(!executable(&m, 0, at));
        }
        for at in range(start, 4 * PAGE).unwrap() {
            assert!(executable(&m, 0, at));
            assert!(!writable(&m, 0, at, PAGE));
        }
    }
}

#[test]
fn planned_commit_rejects_bad_permissions_and_frames_before_publication() {
    let start = BASE + (1 << 39) - PAGE;
    let mut m = Observed {
        ram: Ram(vec![[0; ENTRIES]; 10]),
        reads: Cell::new(0),
        writes: 0,
    };
    for rights in [6, 7, 8] {
        let prot = Protection::isolated(rights);
        assert!(prepare_commit(&mut m, 0, start, 2 * PAGE, prot).is_none());
    }
    let rw = Protection::isolated(3);
    for fresh in [frames(7), frames(9)] {
        let plan = prepare_commit(&mut m, 0, start, 2 * PAGE, rw).unwrap();
        assert_eq!(plan.frame_count(), 8);
        assert!(plan.commit(&fresh).is_none());
    }
    for bad in [0, 8 * PAGE + 1, (8 * PAGE) | NO_EXEC, 10 * PAGE] {
        let mut fresh = frames(8);
        fresh[7] = bad;
        let plan = prepare_commit(&mut m, 0, start, 2 * PAGE, rw).unwrap();
        assert!(plan.commit(&fresh).is_none());
    }
    assert_eq!(m.writes, 0);
    // Abandon an allocation, then occupy the last page in a new operation.
    // A later plan must check the complete, current destination again.
    {
        let plan = prepare_commit(&mut m, 0, start, 2 * PAGE, rw).unwrap();
        assert_eq!(plan.frame_count(), 8);
    }
    assert_eq!(m.writes, 0);
    commit(&mut m, 0, start + PAGE, PAGE, rw, &frames(4)).unwrap();
    m.writes = 0;
    assert!(prepare_commit(&mut m, 0, start, 2 * PAGE, rw).is_none());
    assert_eq!(m.writes, 0);
    assert!(!accessible(&m, 0, start));
    assert!(writable(&m, 0, start + PAGE, PAGE));
}

#[test]
fn data_prefix_protects_tables_and_preserves_virtual_order() {
    let mut ram = Ram(vec![[0; ENTRIES]; 12]);
    let pool = frames(11);
    let at = BASE + LIMIT - 3 * PAGE;
    let code = Protection::isolated(5);
    // Initial base has three missing tables. The last two frames hold
    // real bytes and must never be treated as page tables.
    ram.frame_mut(pool[3]).unwrap().fill(42);
    ram.frame_mut(pool[4]).unwrap().fill(43);
    let p = prepare_commit(&mut ram, 0, at, 2 * PAGE, code).unwrap();
    assert_eq!(p.data_frame_start(), Some(3));
    assert_eq!(p.frame_count(), 5);
    p.commit(&pool[..5]).unwrap();
    for (i, addr) in [at, at + PAGE].into_iter().enumerate() {
        let (_, v) = leaf(&ram, 0, addr).unwrap();
        assert_eq!(v & ADDR_MASK, pool[3 + i]);
        assert_eq!(ram.frame(v & ADDR_MASK).unwrap()[7], 42 + i as u64);
        assert!(executable(&ram, 0, addr));
        assert!(!writable(&ram, 0, addr, 1));
    }

    let last = at + 2 * PAGE;
    let snapshot = ram.0.clone();
    {
        let p = prepare_commit(&mut ram, 0, last, 2 * PAGE, code).unwrap();
        assert_eq!(p.data_frame_start(), None);
    }
    assert_eq!(ram.0, snapshot);
    // The last page in this table needs no new tables. The first page in
    // the next table must reserve one new PT before the initial data.
    let p = prepare_commit(&mut ram, 0, last, PAGE, code).unwrap();
    assert_eq!(p.data_frame_start(), Some(0));
    p.commit(&pool[5..6]).unwrap();
    let p = prepare_commit(&mut ram, 0, last + PAGE, PAGE, code).unwrap();
    assert_eq!(p.data_frame_start(), Some(1));
    p.commit(&pool[6..8]).unwrap();
    assert_eq!(leaf(&ram, 0, last).unwrap().1 & ADDR_MASK, pool[5]);
    assert_eq!(leaf(&ram, 0, last + PAGE).unwrap().1 & ADDR_MASK, pool[7]);
}

#[test]
fn one_walk_per_table_even_across_a_pml4_boundary() {
    for (start, tables) in [
        (BASE, 3),
        (BASE + PAGE, 4),
        (BASE + (1 << 30) - PAGE, 5),
        (BASE + (1 << 39) - 255 * PAGE, 6),
        (END - LIMIT, 3),
    ] {
        let n = 512 + tables;
        let mut m = Observed {
            ram: Ram(vec![[0; ENTRIES]; n + 1]),
            reads: Cell::new(0),
            writes: 0,
        };
        let pool = frames(n as u64);
        assert_eq!(required(&m, 0, start, LIMIT), Some(n));
        assert!(m.reads.replace(0) <= 2);
        let rw = Protection::isolated(3);
        assert_eq!(commit(&mut m, 0, start, LIMIT, rw, &pool), Some(()));
        assert!(m.reads.replace(0) <= n + 2);
        assert!(m.writes <= 8);
        m.writes = 0;
        assert!(writable(&m, 0, start + 1, LIMIT - 2));
        assert!(m.reads.replace(0) <= 8);
        let ro = Protection::isolated(1);
        assert_eq!(
            protect_with_flush(&mut m, 0, start, LIMIT, ro),
            Some(ProtectionFlush::Root)
        );
        assert!(m.reads.replace(0) <= 8);
        assert!(m.writes <= 2);
        for at in range(start, LIMIT).unwrap() {
            assert!(readable(&m, 0, at, PAGE));
            assert!(!writable(&m, 0, at, 1));
            assert!(!executable(&m, 0, at));
        }
        m.reads.set(0);
        m.writes = 0;
        let mut released = Vec::new();
        assert_eq!(
            unmap(&mut m, 0, start, LIMIT, |f| released.push(f)),
            Some(n)
        );
        assert!(m.reads.get() <= 12 && m.writes <= 8);
        released.sort_unstable();
        assert_eq!(released, pool);
        assert!(m.ram.0[0].iter().all(|&entry| entry == 0));
    }
}

#[test]
fn invalid_last_entry_cannot_hide_behind_valid_prefix_or_mutate_it() {
    let edge = BASE + (1 << 39);
    let at = edge - 4 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 12]);
    commit(&mut ram, 0, at, 5 * PAGE, 3, &frames(11)).unwrap();
    let (pt, good) = leaf(&ram, 0, edge).unwrap();
    for malformed in [
        0,
        good | HUGE,
        good & !PRIVATE,
        good & !PRESENT,
        good & !ADDR_MASK,
    ] {
        ram.frame_mut(pt).unwrap()[0] = malformed;
        assert!(!readable(&ram, 0, at + 1, 4 * PAGE));
        assert!(!writable(&ram, 0, edge - 1, 2));
        let before = ram.0.clone();
        assert!(protect(&mut ram, 0, at, 5 * PAGE, 1).is_none());
        assert_eq!(ram.0, before);
    }
    ram.frame_mut(pt).unwrap()[0] = good;
    assert_eq!(unmap(&mut ram, 0, at, 4 * PAGE, |_| {}), Some(7));
    let before = ram.0.clone();
    assert!(required(&ram, 0, at, 5 * PAGE).is_none());
    assert!(commit(&mut ram, 0, at, 5 * PAGE, 3, &frames(11)).is_none());
    assert_eq!(ram.0, before);
}

#[test]
fn unaligned_maximum_checks_the_extra_page_and_both_endpoints() {
    let mut ram = Ram(vec![[0; ENTRIES]; 518]);
    commit(&mut ram, 0, BASE, LIMIT, 3, &frames(515)).unwrap();
    let end = BASE + LIMIT;
    assert!(writable(&ram, 0, BASE, LIMIT));
    assert!(!readable(&ram, 0, BASE + 1, LIMIT));
    commit(&mut ram, 0, end, PAGE, 1, &[516 * PAGE, 517 * PAGE]).unwrap();
    assert!(readable(&ram, 0, BASE + 1, LIMIT));
    assert!(!writable(&ram, 0, BASE + 1, LIMIT));
    assert!(!readable(&ram, 0, BASE, LIMIT + 1));
    protect(&mut ram, 0, BASE, PAGE, 0).unwrap();
    assert!(!readable(&ram, 0, BASE + PAGE - 1, LIMIT));
    assert!(readable(&ram, 0, BASE + PAGE, LIMIT));
}

#[test]
fn every_offset_preserves_leaf_order_and_bounded_work() {
    for n in 0..512 {
        for len in [PAGE, 2 * PAGE, 173 * PAGE, LIMIT] {
            let at = BASE + n * PAGE;
            let mut next = at;
            let mut visits = 0;
            for (page, slots) in Runs::new(at, len).unwrap() {
                visits += 1;
                assert_eq!(next, page);
                assert!(!slots.is_empty() && slots.end <= ENTRIES);
                for slot in slots {
                    assert_eq!(slot, index(next, 12));
                    next += PAGE;
                }
            }
            assert_eq!(next, at + len);
            assert!(visits <= 2);
        }
    }
}

#[test]
fn direct_checks_validate_all_levels_and_dont_retain_parent_tables() {
    let mut ram = Ram(vec![[0; ENTRIES]; 8]);
    let at = BASE + 5 * LIMIT + 7 * PAGE;
    commit(&mut ram, 0, at, PAGE * 2, 3, &frames(5)).unwrap();
    let (parents, depth) = path(&ram, 0, at).unwrap();
    assert_eq!(depth, 3);
    for (level, shift) in LEVELS.into_iter().enumerate() {
        let index = index(at, shift);
        let frame = parents[level];
        let saved = ram.frame(frame).unwrap()[index];
        let checked = |mem: &Ram, valid| {
            assert_eq!(readable(mem, 0, at + 22, 8), valid);
            assert_eq!(writable(mem, 0, at + PAGE - 1, 2), valid);
            let backing: &dyn FrameMemory = mem;
            assert_eq!(readable(backing, 0, at + PAGE - 1, 2), valid);
            assert_eq!(writable(backing, 0, at + 22, 8), valid);
        };
        for broken in [
            0,
            TABLE,
            saved | HUGE,
            saved & !PRIVATE,
            saved & !PRESENT,
            saved & !WRITABLE,
            saved & !USER,
            TABLE | 19 * PAGE,
        ] {
            checked(&ram, true);
            ram.frame_mut(frame).unwrap()[index] = broken;
            checked(&ram, false);
            ram.frame_mut(frame).unwrap()[index] = saved;
        }
        // Hardware may set the accessed bit between two checks.
        ram.frame_mut(frame).unwrap()[index] |= 1 << 5;
        checked(&ram, true);
    }
}
