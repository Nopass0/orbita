use super::*;
use core::cell::Cell;

mod program;

#[test]
fn initialized_image_chunks_stop_at_every_table_even_across_a_root_slot() {
    let ram = Ram(vec![[0; ENTRIES]; 2]);
    let start = BASE + (1 << 39) - PAGE;
    let data: Vec<u8> = (0..PAGE + LIMIT + 51).map(|i| (i % 251) as u8).collect();
    let len = 3 * LIMIT;
    let mut at = start;
    let mut offset = 0;
    let mut seen = Vec::new();
    for (address, span, part) in image_chunks(start, len, &data).unwrap() {
        assert_eq!(address, at);
        assert!(span > 0 && span <= LIMIT);
        assert_eq!(address / LIMIT, (address + span - 1) / LIMIT);
        assert!(required(&ram, PAGE, address, span).is_some());
        assert_eq!(part, &data[offset..(offset + span as usize).min(data.len())]);
        seen.push((span, part.len()));
        at += span;
        offset += part.len();
    }
    assert_eq!(at, start + len);
    assert_eq!(offset, data.len());
    assert_eq!(seen, [(PAGE, PAGE as usize), (LIMIT, LIMIT as usize),
                      (LIMIT, 51), (LIMIT - PAGE, 0)]);
}

#[test]
fn image_chunks_validate_the_whole_mapping_before_the_first_commit() {
    for (start, len) in [
        (BASE - PAGE, PAGE), (BASE + 1, PAGE), (BASE, PAGE - 1),
        (BASE, 0), (END - PAGE, 2 * PAGE), (END, PAGE), (BASE, u64::MAX - PAGE + 1),
    ] {
        assert!(image_chunks(start, len, &[]).is_none());
    }
    assert!(image_chunks(BASE, PAGE, &[1; PAGE as usize + 1]).is_none());
    let last = image_chunks(END - PAGE, PAGE, &[]).unwrap().collect::<Vec<_>>();
    assert_eq!(last, [(END - PAGE, PAGE, &[][..])]);
}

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
fn one_full_stack_table_publishes_rw_nx_once_after_validating_the_last_frame() {
    let at = BASE + 8 * LIMIT;
    let pool = frames(3 + ENTRIES as u64);
    let mut mem = Observed {
        ram: Ram(vec![[0; ENTRIES]; pool.len() + 1]),
        reads: Cell::new(0),
        writes: 0,
    };
    let rw = Protection::isolated(3);
    let mut bad = pool.clone();
    *bad.last_mut().unwrap() += PAGE;
    let plan = prepare_commit(&mut mem, 0, at, LIMIT, rw).unwrap();
    assert_eq!(plan.data_frame_start(), Some(3));
    assert!(plan.commit(&bad).is_none());
    assert_eq!(mem.writes, 0);
    assert!(!accessible(&mem, 0, at));

    mem.reads.set(0);
    prepare_commit(&mut mem, 0, at, LIMIT, rw)
        .unwrap()
        .commit(&pool)
        .unwrap();
    assert!(mem.reads.get() <= pool.len() + 1);
    assert_eq!(mem.writes, 4);
    assert!(!accessible(&mem, 0, at - 1));
    assert!(!accessible(&mem, 0, at + LIMIT));
    for (va, &frame) in range(at, LIMIT).unwrap().zip(&pool[3..]) {
        let flags = leaf(&mem, 0, va).unwrap().1;
        assert_eq!(flags & ADDR_MASK, frame);
        assert_eq!(flags & (USER | WRITABLE | NO_EXEC), USER | WRITABLE | NO_EXEC);
    }
    assert_eq!(unmap(&mut mem, 0, at, LIMIT, |_| {}), Some(pool.len()));
    assert!(!accessible(&mem, 0, at));
}

#[test]
fn fork_and_import_check_whole_tables_at_different_offsets() {
    let src = BASE + (1 << 39) - 173 * PAGE;
    let dst = END - LIMIT - 381 * PAGE;
    let parked = 1600 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 1601]);
    let mut pool = frames(1599);
    let first = required(&ram, 0, src, LIMIT).unwrap();
    let second = first + required(&ram, parked, src, LIMIT).unwrap();
    let rx = Protection::isolated(5);
    commit(&mut ram, 0, src, LIMIT, rx, &pool[..first]).unwrap();
    let edge = src + 173 * PAGE;
    for (at, prot) in [(edge - PAGE, 3), (edge, 0), (src + LIMIT - PAGE, 1)] {
        protect(&mut ram, 0, at, PAGE, Protection::isolated(prot)).unwrap();
    }
    for at in range(src, LIMIT).unwrap() {
        let frame = leaf(&ram, 0, at).unwrap().1 & ADDR_MASK;
        ram.frame_mut(frame).unwrap()[ENTRIES - 1] = at;
    }
    // Neither table placement nor ledger banks need to be ascending.
    pool[first..second].reverse();
    let mut m = Observed {
        ram,
        reads: Cell::new(0),
        writes: 0,
    };
    duplicate(&mut m, 0, parked, src, LIMIT, &pool[first..second]).unwrap();
    // Five frame reads per page including the fresh frame check. Only
    // table walks and checks for the six new parent frames remain.
    assert!(m.reads.get() <= 5 * ENTRIES + 24);
    assert!(m.writes <= 2 * ENTRIES + 8);
    for at in range(src, LIMIT).unwrap() {
        let old = leaf(&m, 0, at).unwrap().1;
        let new = leaf(&m, parked, at).unwrap().1;
        assert_ne!(old & ADDR_MASK, new & ADDR_MASK);
        assert_eq!(old & !ADDR_MASK, new & !ADDR_MASK);
        assert_eq!(m.frame(new & ADDR_MASK).unwrap()[ENTRIES - 1], at);
    }

    protect(&mut m, parked, edge, PAGE, rx).unwrap();
    let last = second + required(&m, 0, dst, LIMIT).unwrap();
    let ro = Protection::isolated(1);
    commit(&mut m, 0, dst, LIMIT, ro, &pool[second..last]).unwrap();
    let mut refs = Aliases::default();
    m.reads.set(0);
    m.writes = 0;
    let displaced = refs.share_from(&mut m, parked, 0, src, dst, LIMIT).unwrap();
    // Three pairs of tables cover the misaligned boundaries. Check the
    // backing of all 512 pairs, then publish into two destination tables.
    assert!(m.reads.get() <= 2 * ENTRIES + 3 * 8);
    assert!(m.writes <= 2 * 2);
    assert_eq!(refs.extra(), ENTRIES);
    assert_eq!(displaced.len(), ENTRIES);
    m.reads.set(0);
    assert_eq!(refs.private_count(&m, 0, dst, LIMIT), Some(ENTRIES));
    assert!(m.reads.get() <= ENTRIES + 2 * 4);
    for at in range(dst, LIMIT).unwrap() {
        let entry = leaf(&m, 0, at).unwrap().1;
        assert_eq!(entry & !ADDR_MASK, ro.flags().unwrap());
        assert_eq!(
            m.frame(entry & ADDR_MASK).unwrap()[ENTRIES - 1],
            src + (at - dst)
        );
    }
    let mut freed = displaced;
    for root in [parked, 0] {
        detach(&mut m, root).release(&m, |f| {
            if refs.release(f) {
                freed.push(f);
            }
        });
    }
    freed.sort_unstable();
    assert_eq!(freed, frames(last as u64));
    assert_eq!(refs.extra(), 0);
}

#[test]
fn invalid_tail_on_either_side_leaves_fork_and_aliases_unchanged() {
    let src = BASE + (1 << 30) - 2 * PAGE;
    let dst = END - LIMIT - 4 * PAGE;
    let len = 5 * PAGE;
    let parked = 39 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 40]);
    let pool = frames(38);
    let a = required(&ram, parked, src, len).unwrap();
    let b = a + required(&ram, 0, dst, len).unwrap();
    commit(&mut ram, parked, src, len, 3, &pool[..a]).unwrap();
    commit(&mut ram, 0, dst, len, 3, &pool[a..b]).unwrap();
    let fresh = &pool[b..b + required(&ram, 0, src, len).unwrap()];
    let mut refs = Aliases::default();
    let mut m = Observed {
        ram,
        reads: Cell::new(0),
        writes: 0,
    };
    for (root, base) in [(parked, src), (0, dst)] {
        let at = base + len - PAGE;
        let slot = index(at, 12);
        let (pt, good) = leaf(&m, root, at).unwrap();
        for bad in [
            0,
            good | HUGE,
            good & !PRIVATE,
            good & !PRESENT,
            good & !ADDR_MASK,
            (good & !ADDR_MASK) | (40 * PAGE),
        ] {
            m.ram.frame_mut(pt).unwrap()[slot] = bad;
            let saved = m.ram.0.clone();
            if root == parked {
                assert!(duplicate(&mut m, parked, 0, src, len, fresh).is_none());
            }
            assert!(refs.share_from(&mut m, parked, 0, src, dst, len).is_none());
            assert!(refs.share(&mut m, parked, 0, src, dst, len).is_none());
            assert_eq!(m.writes, 0);
            assert_eq!(m.ram.0, saved);
            assert_eq!(refs.extra(), 0);
        }
        m.ram.frame_mut(pt).unwrap()[slot] = good;
    }
    // The last source is readable but cannot be imported as writable.
    protect(&mut m.ram, parked, src + len - PAGE, PAGE, 1).unwrap();
    let saved = m.ram.0.clone();
    assert!(refs.share_from(&mut m, parked, 0, src, dst, len).is_none());
    assert_eq!(m.writes, 0);
    assert_eq!(m.ram.0, saved);
    assert_eq!(refs.extra(), 0);
}

#[test]
fn fork_and_import_accept_the_last_page_only_inside_the_sparse_window() {
    let src = END - PAGE;
    let parked = 13 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 14]);
    let pool = frames(12);
    let mut refs = Aliases::default();
    commit(&mut ram, 0, src, PAGE, 1, &pool[..4]).unwrap();
    commit(&mut ram, 0, BASE, PAGE, 1, &pool[4..8]).unwrap();
    assert!(duplicate(&mut ram, 0, parked, src, 2 * PAGE, &pool[8..]).is_none());
    duplicate(&mut ram, 0, parked, src, PAGE, &pool[8..]).unwrap();
    let before = ram.0.clone();
    for (from, to) in [(src, BASE), (BASE, src), (u64::MAX - PAGE + 1, BASE)] {
        assert!(
            refs.share_from(&mut ram, parked, 0, from, to, 2 * PAGE)
                .is_none()
        );
    }
    assert_eq!(ram.0, before);
    assert_eq!(refs.extra(), 0);
    assert_eq!(
        refs.share_from(&mut ram, parked, 0, src, BASE, PAGE),
        Some(vec![8 * PAGE])
    );
    assert_eq!(refs.extra(), 1);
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
