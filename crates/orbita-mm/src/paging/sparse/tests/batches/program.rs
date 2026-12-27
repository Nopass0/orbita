use super::*;

#[test]
fn program_mapping_extends_each_partial_chain_without_replacing_its_siblings() {
    let parked = 24 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 25]);
    let pool = frames(23);
    let ro = Protection::isolated(1);
    commit(&mut ram, 0, BASE, PAGE, ro, &pool[..4]).unwrap();
    let original = leaf(&ram, 0, BASE).unwrap().1;
    let mut refs = Aliases::default();
    let mut used = 4;
    let destinations = [
        (BASE, 3),
        (BASE + PAGE, 0),
        (BASE + LIMIT, 1),
        (BASE + (1 << 30), 2),
        (BASE + (1 << 39), 3),
    ];
    for (i, &(dst, missing)) in destinations.iter().enumerate() {
        assert_eq!(required(&ram, parked, dst, PAGE), Some(1 + missing));
        let fresh = &pool[used..used + missing];
        if missing > 0 {
            let saved = ram.0.clone();
            assert!(
                refs.map_program(&mut ram, (0, BASE), (parked, dst), PAGE, 1, &fresh[1..])
                    .is_none()
            );
            assert_eq!(ram.0, saved);
            assert_eq!(refs.extra(), i);
        }
        refs.map_program(&mut ram, (0, BASE), (parked, dst), PAGE, 1, fresh)
            .unwrap();
        used += missing;
        assert_eq!(refs.extra(), i + 1);
        for &(at, _) in &destinations[..=i] {
            assert_eq!(leaf(&ram, parked, at).unwrap().1, original);
        }
    }
    let mut freed = Vec::new();
    for root in [0, parked] {
        detach(&mut ram, root).release(&ram, |f| {
            if refs.release(f) {
                freed.push(f);
            }
        });
    }
    freed.sort_unstable();
    assert_eq!(freed, frames(used as u64));
    assert_eq!(refs.extra(), 0);
}

#[test]
fn program_fork_and_relocated_exec_allocate_only_tables_and_release_once() {
    let src = BASE + (1 << 39) - 173 * PAGE;
    let dst = END - LIMIT;
    let parked = 600 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 601]);
    let mut pool = frames(599);
    let base = required(&ram, 0, src, LIMIT).unwrap();
    let rx = Protection::isolated(5);
    commit(&mut ram, 0, src, LIMIT, rx, &pool[..base]).unwrap();
    for at in range(src, LIMIT).unwrap() {
        let (pt, old) = leaf(&ram, 0, at).unwrap();
        ram.frame_mut(pt).unwrap()[index(at, 12)] |= (1 << 5) | (1 << 6);
        ram.frame_mut(old & ADDR_MASK).unwrap()[ENTRIES - 1] = at;
    }

    let mut refs = Aliases::default();
    let mut used = base;
    let mut logical = base;
    // Both sides of the PML4 boundary need all three new tables.
    for (at, slots) in Runs::new(src, LIMIT).unwrap() {
        let n = slots.len() as u64 * PAGE;
        let count = required(&ram, parked, at, n).unwrap();
        let end = used + count - slots.len();
        assert_eq!(end - used, 3);
        pool[used..end].reverse();
        refs.map_program(&mut ram, (0, at), (parked, at), n, 5, &pool[used..end])
            .unwrap();
        used = end;
        logical += count;
        assert_eq!(logical - refs.extra(), used);
    }
    assert_eq!(refs.extra(), ENTRIES);

    // A single destination table can take pages from two source tables.
    let count = required(&ram, 0, dst, LIMIT).unwrap();
    let end = used + count - ENTRIES;
    let mut m = Observed {
        ram,
        reads: Cell::new(0),
        writes: 0,
    };
    refs.map_program(&mut m, (parked, src), (0, dst), LIMIT, 5, &pool[used..end])
        .unwrap();
    assert!(m.reads.get() <= ENTRIES + 16);
    assert!(m.writes <= 8);
    assert_eq!(refs.extra(), 2 * ENTRIES);
    assert_eq!(logical + count - refs.extra(), end);
    assert!(!writable(&m, 0, dst, LIMIT));
    for at in range(src, LIMIT).unwrap() {
        let frame = leaf(&m, 0, at).unwrap().1 & ADDR_MASK;
        assert_eq!(leaf(&m, parked, at).unwrap().1, frame | rx.flags().unwrap());
        let imported = leaf(&m, 0, dst + (at - src)).unwrap().1;
        assert_eq!(imported, frame | rx.flags().unwrap());
        assert_eq!(m.frame(frame).unwrap()[ENTRIES - 1], at);
    }
    let mut freed = Vec::new();
    for root in [parked, 0] {
        detach(&mut m, root).release(&m, |f| {
            if refs.release(f) {
                freed.push(f);
            }
        });
    }
    freed.sort_unstable();
    assert_eq!(freed, frames(end as u64));
    assert_eq!(refs.extra(), 0);
}

#[test]
fn program_pages_detach_on_either_side_and_survive_fixed_replacement() {
    let parked = 24 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 25]);
    let mut refs = Aliases::default();
    let pool = frames(23);
    let ro = Protection::isolated(1);
    let rw = Protection::isolated(3);
    commit(&mut ram, 0, BASE, 4 * PAGE, ro, &pool[..7]).unwrap();
    for at in range(BASE, 4 * PAGE).unwrap() {
        let frame = leaf(&ram, 0, at).unwrap().1 & ADDR_MASK;
        ram.frame_mut(frame).unwrap()[0] = at;
        let tables = if at == BASE { &pool[7..10] } else { &[][..] };
        refs.map_program(&mut ram, (0, at), (parked, at), PAGE, 1, tables)
            .unwrap();
        assert!(!executable(&ram, parked, at));
        assert!(!writable(&ram, parked, at, 1));
    }
    assert_eq!(refs.extra(), 4);
    for (i, (root, peer)) in [(0, parked), (parked, 0)].into_iter().enumerate() {
        let at = BASE + i as u64 * PAGE;
        assert_eq!(refs.private_count(&ram, root, at, PAGE), Some(1));
        assert!(refs.private_copy(&mut ram, root, at, PAGE, &[]).is_none());
        assert_eq!(
            leaf(&ram, peer, at).unwrap().1,
            leaf(&ram, root, at).unwrap().1
        );
        assert!(!writable(&ram, root, at, 1));
        let fresh = pool[10 + i];
        refs.private_copy(&mut ram, root, at, PAGE, &[fresh])
            .unwrap();
        protect(&mut ram, root, at, PAGE, rw).unwrap();
        assert!(writable(&ram, root, at, 1));
        assert_eq!(leaf(&ram, root, at).unwrap().1 & ADDR_MASK, fresh);
        assert_eq!(ram.frame(fresh).unwrap()[0], at);
        ram.frame_mut(fresh).unwrap()[0] = 123;
        let old = leaf(&ram, peer, at).unwrap().1;
        assert_eq!(old & !ADDR_MASK, ro.flags().unwrap());
        assert_eq!(ram.frame(old & ADDR_MASK).unwrap()[0], at);
    }
    let replace = BASE + 2 * PAGE;
    assert_eq!(
        unmap(&mut ram, 0, replace, PAGE, |f| assert!(!refs.release(f))),
        Some(1)
    );
    commit(&mut ram, 0, replace, PAGE, rw, &pool[12..13]).unwrap();
    let old = leaf(&ram, parked, replace).unwrap().1 & ADDR_MASK;
    assert_eq!(ram.frame(old).unwrap()[0], replace);
    assert_eq!(ram.frame(pool[12]).unwrap()[0], 0);
    assert_eq!(refs.extra(), 1);
    let mut freed = Vec::new();
    for root in [0, parked] {
        detach(&mut ram, root).release(&ram, |f| {
            if refs.release(f) {
                freed.push(f);
            }
        });
    }
    freed.sort_unstable();
    assert_eq!(freed, frames(13));
    assert_eq!(refs.extra(), 0);
}

#[test]
fn program_import_rejects_bad_sources_destinations_and_tables_atomically() {
    let parked = 24 * PAGE;
    let src = BASE + LIMIT - PAGE;
    let dst = END - 2 * PAGE;
    let len = 2 * PAGE;
    let mut ram = Ram(vec![[0; ENTRIES]; 25]);
    let pool = frames(23);
    let ro = Protection::isolated(1);
    let mut refs = Aliases::default();
    commit(&mut ram, 0, src, len, ro, &pool[..6]).unwrap();
    let fresh = &pool[6..9];
    let (pt, good) = leaf(&ram, 0, src + PAGE).unwrap();
    let slot = index(src + PAGE, 12);
    for bad in [
        0,
        good | HUGE,
        good | WRITABLE,
        good & !NO_EXEC,
        good & !USER,
        good & !PRIVATE,
        good & !PRESENT,
        good & !ADDR_MASK,
        (good & !ADDR_MASK) | (25 * PAGE),
    ] {
        ram.frame_mut(pt).unwrap()[slot] = bad;
        let saved = ram.0.clone();
        assert!(
            refs.map_program(&mut ram, (0, src), (parked, dst), len, 1, fresh)
                .is_none()
        );
        assert_eq!(ram.0, saved);
        assert_eq!(refs.extra(), 0);
    }
    ram.frame_mut(pt).unwrap()[slot] = good;
    let saved = ram.0.clone();
    for prot in [0, 2, 3, 4, 5, 6, 7, 8] {
        assert!(
            refs.map_program(&mut ram, (0, src), (parked, dst), len, prot, fresh)
                .is_none()
        );
    }
    for (from, root, to, n) in [
        (src, 0, dst, len),
        (src, parked, src, len),
        (src + 1, parked, dst, len),
        (src, parked, dst + 1, PAGE),
        (src, parked, dst + PAGE, len),
        (src, parked, dst, 0),
        (src, parked, dst, len - 1),
        (src, parked, BASE, LIMIT + PAGE),
    ] {
        assert!(
            refs.map_program(&mut ram, (0, from), (root, to), n, 1, fresh)
                .is_none()
        );
    }
    for tables in [
        &fresh[..2],
        &pool[6..10],
        &[0, pool[7], pool[8]],
        &[parked, pool[7], pool[8]],
        &[pool[6], pool[6], pool[8]],
        &[pool[6], pool[7], pool[8] + 1],
        &[pool[6], pool[7], good & ADDR_MASK],
        &[pool[6], pool[7], 25 * PAGE],
    ] {
        assert!(
            refs.map_program(&mut ram, (0, src), (parked, dst), len, 1, tables)
                .is_none()
        );
    }
    assert_eq!(ram.0, saved);
    assert_eq!(refs.extra(), 0);
    ram.frame_mut(fresh[2]).unwrap()[0] = 1;
    let saved = ram.0.clone();
    assert!(
        refs.map_program(&mut ram, (0, src), (parked, dst), len, 1, fresh)
            .is_none()
    );
    assert_eq!(ram.0, saved);
    assert_eq!(refs.extra(), 0);
    ram.frame_mut(fresh[2]).unwrap()[0] = 0;
    // A conflict on the very last destination leaf cannot charge or fill the first.
    refs.map_program(
        &mut ram,
        (0, src + PAGE),
        (parked, dst + PAGE),
        PAGE,
        1,
        fresh,
    )
    .unwrap();
    let saved = ram.0.clone();
    assert!(
        refs.map_program(&mut ram, (0, src), (parked, dst), len, 1, &[])
            .is_none()
    );
    assert_eq!(ram.0, saved);
    assert_eq!(refs.extra(), 1);
}
