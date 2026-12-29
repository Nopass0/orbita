use super::*;

const ROOT: u64 = PAGE;
const CHILD: u64 = 2 * PAGE;
const SECOND: u64 = 3 * PAGE;
const ONE: u64 = 8 * PAGE;
const TWO: u64 = 9 * PAGE;
fn rw() -> Protection {
    Protection::isolated(3)
}
fn live(frame: u64) -> bool {
    frame != 0 && frame % PAGE == 0 && frame < 40 * PAGE
}
fn setup() -> (Ram, Aliases) {
    let mut ram = Ram(vec![[0; ENTRIES]; 40]);
    commit(
        &mut ram,
        ROOT,
        BASE,
        2 * PAGE,
        rw(),
        &[5 * PAGE, 6 * PAGE, 7 * PAGE, ONE, TWO],
    )
    .unwrap();
    for i in 0..ENTRIES {
        ram.0[8][i] = (i as u64).wrapping_mul(0xfd3b);
        ram.0[9][i] = !(i as u64);
    }
    (ram, Aliases::default())
}
fn fork(ram: &mut Ram, a: &mut Aliases) {
    a.fork_private(
        ram,
        ROOT,
        CHILD,
        BASE,
        2 * PAGE,
        &[10 * PAGE, 11 * PAGE, 12 * PAGE],
        live,
    )
    .unwrap();
    for root in [ROOT, CHILD] {
        assert!(readable(ram, root, BASE, 2 * PAGE));
        assert!(!writable(ram, root, BASE, 1));
        assert!(!executable(ram, root, BASE));
    }
    assert_eq!((a.extra(), a.pending_writes()), (2, 2));
}
fn phys(ram: &Ram, root: u64, addr: u64) -> u64 {
    leaf(ram, root, addr).unwrap().1 & ADDR_MASK
}

#[test]
fn first_writer_gets_every_byte_and_last_owner_promotes_without_allocating() {
    for (first, second) in [(ROOT, CHILD), (CHILD, ROOT)] {
        let (mut ram, mut a) = setup();
        fork(&mut ram, &mut a);
        let offset = BASE + PAGE - 1;
        assert_eq!(
            a.resolve_write(&mut ram, first, offset, 7, live, || Some(13 * PAGE)),
            Some(true)
        );
        assert_eq!(a.pending_writes(), 1);
        assert_eq!(a.extra(), 1);
        assert_eq!(ram.0[8], ram.0[13]);
        assert_eq!(phys(&ram, first, offset), 13 * PAGE);
        assert!(writable(&ram, first, BASE, PAGE));
        assert!(!writable(&ram, first, BASE, PAGE + 1));
        assert!(!executable(&ram, first, offset));
        ram.0[13][ENTRIES - 1] = 4;
        assert_ne!(ram.0[8][ENTRIES - 1], 4);
        assert_eq!(
            a.resolve_write(&mut ram, second, offset, 7, live, || panic!()),
            Some(false)
        );
        assert_eq!(phys(&ram, second, offset), ONE);
        assert_eq!(
            a.resolve_write(&mut ram, second, offset, 7, live, || panic!()),
            None
        );
        assert_eq!(a.pending_writes(), 1);
        assert!(writable(&ram, second, offset, 1));
    }
}

#[test]
fn faults_fail_closed_on_oom_wrong_access_and_unowned_paths() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    let before = ram.0.clone();
    for bad in [0, 1, 2, 3, 4, 5, 6, 15, 23, 39, 71, 0xffff] {
        assert_eq!(
            a.resolve_write(&mut ram, CHILD, BASE, bad, live, || panic!()),
            None
        );
    }
    for at in [0, BASE - 1, BASE + 2 * PAGE, END, u64::MAX] {
        assert_eq!(
            a.resolve_write(&mut ram, CHILD, at, 7, live, || panic!()),
            None
        );
    }
    for missing in [CHILD, 10 * PAGE, 11 * PAGE, 12 * PAGE, ONE] {
        assert_eq!(
            a.resolve_write(
                &mut ram,
                CHILD,
                BASE,
                7,
                |f| live(f) && f != missing,
                || panic!()
            ),
            None
        );
    }
    for new in [
        None,
        Some(0),
        Some(7),
        Some(ONE),
        Some(TWO),
        Some(CHILD),
        Some(12 * PAGE),
        Some(41 * PAGE),
    ] {
        assert_eq!(
            a.resolve_write(&mut ram, CHILD, BASE, 7, live, || new),
            None
        );
    }
    assert!(ram.0 == before);
    assert_eq!((a.extra(), a.pending_writes()), (2, 2));
}

#[test]
fn none_read_and_execute_do_not_permit_private_writes_or_export_as_code() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    for prot in [0, 1, 5, 4, 0, 1] {
        protect(&mut ram, ROOT, BASE, PAGE, Protection::isolated(prot)).unwrap();
        assert_eq!(executable(&ram, ROOT, BASE), prot & 4 != 0);
        assert_eq!(readable(&ram, ROOT, BASE, 1), prot != 0);
        assert!(!writable(&ram, ROOT, BASE, 1));
        assert_eq!(
            a.resolve_write(&mut ram, ROOT, BASE, 7, live, || panic!()),
            None
        );
        assert_eq!(a.private_count(&ram, ROOT, BASE, PAGE), None);
        assert_eq!(
            a.map_program(
                &mut ram,
                (ROOT, BASE),
                (SECOND, BASE),
                PAGE,
                prot as u32,
                &[14 * PAGE, 15 * PAGE, 16 * PAGE]
            ),
            None
        );
    }
    protect(&mut ram, ROOT, BASE, 2 * PAGE, rw()).unwrap();
    assert!(!writable(&ram, ROOT, BASE, 1));
    assert_eq!(
        a.resolve_write(&mut ram, ROOT, BASE, 7, live, || Some(13 * PAGE)),
        Some(true)
    );
    assert!(!executable(&ram, ROOT, BASE));
    assert!(writable(&ram, ROOT, BASE, 1));
    assert!(!writable(&ram, CHILD, BASE, 1));
}

#[test]
fn repeated_fork_exchange_and_reap_preserve_old_owner_and_accounting() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    a.fork_private(
        &mut ram,
        CHILD,
        SECOND,
        BASE,
        2 * PAGE,
        &[14 * PAGE, 15 * PAGE, 16 * PAGE],
        live,
    )
    .unwrap();
    assert_eq!((a.extra(), a.pending_writes()), (4, 4));
    assert_eq!(
        a.resolve_write(&mut ram, SECOND, BASE, 7, live, || Some(17 * PAGE)),
        Some(true)
    );
    ram.0[17][7] = 555;
    exchange(&mut ram, ROOT, SECOND).unwrap();
    assert_eq!(phys(&ram, ROOT, BASE), 17 * PAGE);
    assert_eq!(phys(&ram, SECOND, BASE), ONE);
    let mut freed = Vec::new();
    for root in [SECOND, CHILD] {
        detach(&mut ram, root).release(&ram, |f| {
            if a.release(f) {
                freed.push(f)
            }
        });
    }
    assert_eq!((a.extra(), a.pending_writes()), (0, 0));
    assert!(freed.contains(&ONE));
    assert!(!freed.contains(&TWO));
    assert!(!freed.contains(&(17 * PAGE)));
    assert_eq!(
        a.resolve_write(&mut ram, ROOT, BASE + PAGE, 7, live, || panic!()),
        Some(false)
    );
    assert_eq!(ram.0[17][7], 555);
}

#[test]
fn publication_rejects_late_conflicts_or_bad_links_without_changing_parent() {
    for missing in [
        ROOT,
        CHILD,
        5 * PAGE,
        6 * PAGE,
        7 * PAGE,
        ONE,
        TWO,
        10 * PAGE,
        11 * PAGE,
        12 * PAGE,
    ] {
        let (mut ram, mut a) = setup();
        let before = ram.0.clone();
        assert_eq!(
            a.fork_private(
                &mut ram,
                ROOT,
                CHILD,
                BASE,
                2 * PAGE,
                &[10 * PAGE, 11 * PAGE, 12 * PAGE],
                |f| live(f) && f != missing
            ),
            None
        );
        assert!(ram.0 == before);
        assert_eq!((a.extra(), a.pending_writes()), (0, 0));
    }
    let (mut ram, mut a) = setup();
    protect(&mut ram, ROOT, BASE + PAGE, PAGE, Protection::isolated(1)).unwrap();
    let before = ram.0.clone();
    assert_eq!(
        a.fork_private(
            &mut ram,
            ROOT,
            CHILD,
            BASE,
            2 * PAGE,
            &[10 * PAGE, 11 * PAGE, 12 * PAGE],
            live
        ),
        None
    );
    assert!(ram.0 == before);
    assert_eq!(a.extra(), 0);
    assert!(writable(&ram, ROOT, BASE, 1));
    protect(&mut ram, ROOT, BASE + PAGE, PAGE, rw()).unwrap();
    fork(&mut ram, &mut a);
    let before = ram.0.clone();
    assert_eq!(
        a.fork_private(&mut ram, ROOT, CHILD, BASE, 2 * PAGE, &[], live),
        None
    );
    assert!(ram.0 == before);
}

#[test]
fn writable_aliases_never_mix_with_private_fork_pages() {
    let (mut ram, mut a) = setup();
    a.share(&mut ram, ROOT, ROOT, BASE, BASE + PAGE, PAGE)
        .unwrap();
    assert_eq!(a.extra(), 1);
    assert_eq!(a.pending_writes(), 0);
    assert_eq!(
        a.fork_private(
            &mut ram,
            ROOT,
            CHILD,
            BASE,
            2 * PAGE,
            &[10 * PAGE, 11 * PAGE, 12 * PAGE],
            live
        ),
        None
    );
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    commit(&mut ram, ROOT, BASE + 2 * PAGE, PAGE, rw(), &[19 * PAGE]).unwrap();
    for (from, to) in [(BASE, BASE + 2 * PAGE), (BASE + 2 * PAGE, BASE)] {
        assert_eq!(a.share(&mut ram, ROOT, ROOT, from, to, PAGE), None);
    }
    assert_eq!(
        a.share_from(&mut ram, CHILD, ROOT, BASE, BASE + 2 * PAGE, PAGE),
        None
    );
    assert_eq!(a.pending_writes(), 2);
}

#[test]
fn page_table_boundary_protection_stays_deferred_until_first_real_write() {
    let mut ram = Ram(vec![[0; ENTRIES]; 40]);
    let at = BASE + LIMIT - 2 * PAGE;
    commit(
        &mut ram,
        ROOT,
        at,
        4 * PAGE,
        rw(),
        &(5..13).map(|i| i * PAGE).collect::<Vec<_>>(),
    )
    .unwrap();
    let mut a = Aliases::default();
    assert_eq!(
        a.fork_private(
            &mut ram,
            ROOT,
            CHILD,
            at,
            4 * PAGE,
            &[13 * PAGE, 14 * PAGE, 15 * PAGE, 16 * PAGE],
            live
        ),
        None
    );
    a.fork_private(
        &mut ram,
        ROOT,
        CHILD,
        at,
        2 * PAGE,
        &[13 * PAGE, 14 * PAGE, 15 * PAGE],
        live,
    )
    .unwrap();
    a.fork_private(
        &mut ram,
        ROOT,
        CHILD,
        at + 2 * PAGE,
        2 * PAGE,
        &[16 * PAGE],
        live,
    )
    .unwrap();
    protect(&mut ram, CHILD, at, 4 * PAGE, Protection::isolated(0)).unwrap();
    protect(&mut ram, CHILD, at, 4 * PAGE, rw()).unwrap();
    for i in 0..4 {
        let address = at + i * PAGE;
        assert!(!writable(&ram, CHILD, address, 1));
        assert_eq!(
            a.resolve_write(&mut ram, CHILD, address, 7, live, || Some((20 + i) * PAGE)),
            Some(true)
        );
        assert_eq!(a.pending_writes(), (3 - i) as usize);
    }
    assert!(writable(&ram, CHILD, at + 5, 4 * PAGE - 9));
    assert!(!writable(&ram, ROOT, at, 1));
}

#[test]
fn full_copy_inherits_logical_write_but_not_the_share_or_an_executable_alias() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    protect(&mut ram, ROOT, BASE + PAGE, PAGE, Protection::isolated(1)).unwrap();
    duplicate(
        &mut ram,
        ROOT,
        SECOND,
        BASE,
        2 * PAGE,
        &[13 * PAGE, 14 * PAGE, 15 * PAGE, 16 * PAGE, 17 * PAGE],
    )
    .unwrap();
    assert!(writable(&ram, SECOND, BASE, PAGE));
    assert!(!writable(&ram, SECOND, BASE + PAGE, 1));
    assert!(!executable(&ram, SECOND, BASE));
    assert!(!private::borrowed(leaf(&ram, SECOND, BASE).unwrap().1));
    assert!(!private::borrowed(
        leaf(&ram, SECOND, BASE + PAGE).unwrap().1
    ));
    assert!(!writable(&ram, ROOT, BASE, 1));
    assert!(
        a.resolve_write(&mut ram, SECOND, BASE, 7, live, || panic!())
            .is_none()
    );
    assert_eq!((a.extra(), a.pending_writes()), (2, 2));
    let child_data = phys(&ram, SECOND, BASE) as usize / PAGE_SIZE;
    assert_eq!(ram.0[child_data], ram.0[8]);
    ram.0[child_data][3] = 42;
    assert_ne!(ram.0[child_data][3], ram.0[8][3]);
}

#[test]
fn private_leaf_keeps_execute_disable_during_permission_transitions() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    protect(&mut ram, ROOT, BASE, PAGE, 3u64).unwrap();
    assert!(!executable(&ram, ROOT, BASE));
    assert!(!writable(&ram, ROOT, BASE, 1));
    assert_eq!(
        a.resolve_write(&mut ram, ROOT, BASE, 7, live, || Some(13 * PAGE)),
        Some(true)
    );
    assert!(writable(&ram, ROOT, BASE, PAGE));
    assert!(!executable(&ram, ROOT, BASE));
}

#[test]
fn eager_copy_restores_logical_write_access_without_inheriting_a_reservation() {
    for prot in [0, 1, 5] {
        let (mut ram, mut a) = setup();
        fork(&mut ram, &mut a);
        protect(&mut ram, ROOT, BASE, PAGE, Protection::isolated(2)).unwrap();
        protect(
            &mut ram,
            ROOT,
            BASE + PAGE,
            PAGE,
            Protection::isolated(prot),
        )
        .unwrap();
        duplicate(
            &mut ram,
            ROOT,
            SECOND,
            BASE,
            2 * PAGE,
            &[13 * PAGE, 14 * PAGE, 15 * PAGE, 16 * PAGE, 17 * PAGE],
        )
        .unwrap();
        assert!(writable(&ram, SECOND, BASE, PAGE));
        assert!(!executable(&ram, SECOND, BASE));
        assert!(!writable(&ram, SECOND, BASE + PAGE, PAGE));
        assert_eq!(readable(&ram, SECOND, BASE + PAGE, 1), prot != 0);
        assert_eq!(executable(&ram, SECOND, BASE + PAGE), prot == 5);
        assert_eq!(ram.0[8], ram.0[16]);
        assert_eq!(ram.0[9], ram.0[17]);
        assert!(!writable(&ram, ROOT, BASE, 1));
        assert!(!writable(&ram, CHILD, BASE, 1));
        assert_eq!((a.extra(), a.pending_writes()), (2, 2));
    }
}

#[test]
fn dropping_a_partially_built_child_leaves_a_promotable_parent() {
    let (mut ram, mut a) = setup();
    a.fork_private(
        &mut ram,
        ROOT,
        CHILD,
        BASE,
        PAGE,
        &[10 * PAGE, 11 * PAGE, 12 * PAGE],
        live,
    )
    .unwrap();
    protect(&mut ram, ROOT, BASE + PAGE, PAGE, Protection::isolated(1)).unwrap();
    assert_eq!(
        a.fork_private(&mut ram, ROOT, CHILD, BASE + PAGE, PAGE, &[], live),
        None
    );
    assert_eq!((a.extra(), a.pending_writes()), (1, 1));
    detach(&mut ram, CHILD).release(&ram, |f| {
        assert_eq!(a.release(f), f != ONE);
    });
    assert_eq!((a.extra(), a.pending_writes()), (0, 0));
    assert_eq!(
        a.resolve_write(&mut ram, ROOT, BASE, 7, live, || panic!()),
        Some(false)
    );
    assert!(writable(&ram, ROOT, BASE, PAGE));
    assert_eq!(phys(&ram, ROOT, BASE), ONE);
    assert!(!writable(&ram, ROOT, BASE + PAGE, 1));
}

#[test]
fn private_reservations_cross_two_physical_banks_beside_an_immutable_alias() {
    let mut ram = Ram(vec![[0; ENTRIES]; 130]);
    let mut a = Aliases::default();
    commit(
        &mut ram,
        ROOT,
        BASE,
        3 * PAGE,
        rw(),
        &[
            5 * PAGE,
            6 * PAGE,
            7 * PAGE,
            126 * PAGE,
            127 * PAGE,
            128 * PAGE,
        ],
    )
    .unwrap();
    protect(&mut ram, ROOT, BASE, PAGE, Protection::isolated(1)).unwrap();
    a.map_program(
        &mut ram,
        (ROOT, BASE),
        (CHILD, BASE),
        PAGE,
        1,
        &[10 * PAGE, 11 * PAGE, 12 * PAGE],
    )
    .unwrap();
    let live = |f: u64| f != 0 && f % PAGE == 0 && f < 130 * PAGE;
    a.fork_private(&mut ram, ROOT, CHILD, BASE + PAGE, 2 * PAGE, &[], live)
        .unwrap();
    assert_eq!((a.extra(), a.pending_writes()), (3, 2));
    for i in 1..=2 {
        let at = BASE + i * PAGE;
        assert_eq!(
            unmap(&mut ram, CHILD, at, PAGE, |f| assert!(!a.release(f))),
            Some(1)
        );
        assert_eq!(
            (a.extra(), a.pending_writes()),
            (3 - i as usize, 2 - i as usize)
        );
        assert_eq!(
            a.resolve_write(&mut ram, ROOT, at, 7, live, || panic!()),
            Some(false)
        );
    }
    // Reuse the old bit 127 as an ordinary writable alias in the surviving bank.
    assert_eq!(
        a.share(&mut ram, ROOT, ROOT, BASE + PAGE, BASE + 2 * PAGE, PAGE),
        Some(vec![128 * PAGE])
    );
    assert_eq!((a.extra(), a.pending_writes()), (2, 0));
    assert_eq!(
        unmap(&mut ram, ROOT, BASE + PAGE, PAGE, |f| assert!(
            !a.release(f)
        )),
        Some(1)
    );
    assert_eq!((a.extra(), a.pending_writes()), (1, 0));
    assert_eq!(phys(&ram, CHILD, BASE), 126 * PAGE);
}

#[test]
fn copyout_second_page_oom_allows_retry_without_changing_either_process_bytes() {
    let (mut ram, mut a) = setup();
    fork(&mut ram, &mut a);
    let old = (ram.0[8], ram.0[9]);
    // Prepare a two-byte write straddling two shared pages. As in the
    // kernel, neither byte is written until *both* pages are writable.
    let edge = BASE + PAGE - 1;
    assert_eq!(
        a.resolve_write(&mut ram, CHILD, edge, 7, live, || Some(13 * PAGE)),
        Some(true)
    );
    assert_eq!(
        a.resolve_write(&mut ram, CHILD, edge + 1, 7, live, || None),
        None
    );
    assert_eq!((a.extra(), a.pending_writes()), (1, 1));
    assert!(!writable(&ram, CHILD, edge, 2));
    assert!(!writable(&ram, ROOT, edge, 1));
    assert_eq!(ram.0[13], old.0);
    assert_eq!((ram.0[8], ram.0[9]), old);
    assert_eq!(phys(&ram, CHILD, edge + 1), TWO);
    // Revoke access while the caller is stopped. Retrying must see the new
    // permissions even though the first leaf has already been detached.
    protect(&mut ram, CHILD, BASE + PAGE, PAGE, Protection::isolated(0)).unwrap();
    assert_eq!(
        a.resolve_write(&mut ram, CHILD, edge + 1, 7, live, || panic!()),
        None
    );
    assert!(!readable(&ram, CHILD, edge, 2));
    assert_eq!((a.extra(), a.pending_writes()), (1, 1));
    protect(&mut ram, CHILD, BASE + PAGE, PAGE, rw()).unwrap();
    assert_eq!(
        a.resolve_write(&mut ram, CHILD, edge + 1, 7, live, || Some(14 * PAGE)),
        Some(true)
    );
    assert_eq!((a.extra(), a.pending_writes()), (0, 0));
    assert!(writable(&ram, CHILD, edge, 2));
    assert_eq!(ram.0[14], old.1);
    ram.0[13][ENTRIES - 1] ^= 0xff00_0000_0000_0000;
    ram.0[14][0] ^= 0xff;
    for at in [edge, edge + 1] {
        assert!(!executable(&ram, CHILD, at));
        assert_eq!(
            a.resolve_write(&mut ram, ROOT, at, 7, live, || panic!()),
            Some(false)
        );
        assert!(!executable(&ram, ROOT, at));
    }
    assert_eq!((ram.0[8], ram.0[9]), old);
}
