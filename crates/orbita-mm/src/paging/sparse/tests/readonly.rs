use super::*;

// A frame can be readable without being writable through FrameMemory.
struct Restricted {
    ram: Ram,
    read_only_from: u64,
}

impl FrameMemory for Restricted {
    fn alloc_frame(&mut self) -> Option<u64> {
        panic!("borrowed mappings must not allocate")
    }

    fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
        self.ram.frame(frame)
    }

    fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
        if frame >= self.read_only_from {
            return None;
        }
        self.ram.frame_mut(frame)
    }
}

#[test]
fn two_roots_borrow_the_same_bytes_with_independent_tables_and_rights() {
    let mut ram = Ram(vec![[0; ENTRIES]; 10]);
    ram.0[8].fill(0x5a5a);
    ram.0[9].fill(0xa5a5);
    let data = ram.0[8..].to_vec();
    let mut mem = Restricted {
        ram,
        read_only_from: 8 * PAGE,
    };
    let parked = 7 * PAGE;
    let tables = frames(6);
    let pages = [9 * PAGE, 8 * PAGE];
    let at = END - 2 * PAGE;
    for (root, rights, prefix) in [(0, 1, &tables[..3]), (parked, 5, &tables[3..])] {
        let prot = Protection::isolated(rights);
        let plan = prepare_commit(&mut mem, root, at, 2 * PAGE, prot).unwrap();
        assert_eq!(plan.data_frame_start(), Some(3));
        plan.commit_readonly(prefix, &pages).unwrap();
        for (addr, frame) in [at, at + PAGE].into_iter().zip(pages) {
            let (pt, entry) = leaf(&mem, root, addr).unwrap();
            assert_eq!(pt, prefix[2]);
            assert_eq!(entry, frame | prot.flags().unwrap());
            assert!(readable(&mem, root, addr, PAGE));
            assert!(!writable(&mem, root, addr, PAGE));
            assert_eq!(executable(&mem, root, addr), rights == 5);
        }
    }
    let mut retired = Vec::new();
    detach(&mut mem, 0).release(&mem, |f| retired.push(f));
    retired.sort_unstable();
    assert_eq!(retired, [PAGE, 2 * PAGE, 3 * PAGE, 8 * PAGE, 9 * PAGE]);
    assert!(executable(&mem, parked, at));
    assert_eq!(&mem.ram.0[8..], data);
}

#[test]
fn full_table_validates_the_last_frame_before_publishing_in_virtual_order() {
    let mut mem = Ram(vec![[0; ENTRIES]; ENTRIES + 7]);
    commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
    let at = BASE + (1 << 30);
    let tables = [5 * PAGE, 6 * PAGE];
    let mut pages = (7..7 + ENTRIES as u64)
        .rev()
        .map(|n| n * PAGE)
        .collect::<Vec<_>>();
    let rx = Protection::isolated(5);
    let saved = mem.0[..7].to_vec();
    pages[ENTRIES - 1] = mem.0.len() as u64 * PAGE;
    let plan = prepare_commit(&mut mem, 0, at, LIMIT, rx).unwrap();
    assert_eq!(plan.data_frame_start(), Some(2));
    assert_eq!(plan.commit_readonly(&tables, &pages), None);
    assert_eq!(&mem.0[..7], saved);

    pages[ENTRIES - 1] = 7 * PAGE;
    prepare_commit(&mut mem, 0, at, LIMIT, rx)
        .unwrap()
        .commit_readonly(&tables, &pages)
        .unwrap();
    for (entry, frame) in mem.frame(tables[1]).unwrap().iter().zip(pages) {
        assert_eq!(*entry, frame | rx.flags().unwrap());
    }
}

#[test]
fn exact_prefix_works_with_an_existing_table_and_at_its_boundary() {
    let mut mem = Ram(vec![[0; ENTRIES]; 8]);
    commit(&mut mem, 0, BASE, PAGE, 3, &frames(4)).unwrap();
    let ro = Protection::isolated(1);
    let at = BASE + LIMIT - PAGE;
    let snapshot = mem.0.clone();
    let plan = prepare_commit(&mut mem, 0, at, 2 * PAGE, ro).unwrap();
    assert_eq!(plan.frame_count(), 3);
    assert_eq!(
        plan.commit_readonly(&[5 * PAGE], &[6 * PAGE, 7 * PAGE]),
        None
    );
    assert_eq!(mem.0, snapshot);

    for (addr, tables, page) in [(at, &[][..], 6 * PAGE), (at + PAGE, &[5 * PAGE], 7 * PAGE)] {
        let plan = prepare_commit(&mut mem, 0, addr, PAGE, ro).unwrap();
        assert_eq!(plan.data_frame_start(), Some(tables.len()));
        plan.commit_readonly(tables, &[page]).unwrap();
        assert_eq!(leaf(&mem, 0, addr).unwrap().1 & ADDR_MASK, page);
    }
    assert!(writable(&mem, 0, BASE, PAGE));
    assert!(readable(&mem, 0, at, 2 * PAGE));
    assert!(!writable(&mem, 0, at, 2 * PAGE));
}

#[test]
fn only_read_and_read_execute_can_borrow_pages() {
    let mut mem = Ram(vec![[0; ENTRIES]; 5]);
    let tables = frames(3);
    let saved = mem.0.clone();
    for rights in [0, 2, 3, 4, 6, 7, 8, u64::MAX] {
        for prot in [Protection::from(rights), Protection::isolated(rights)] {
            let result = prepare_commit(&mut mem, 0, BASE, PAGE, prot)
                .and_then(|p| p.commit_readonly(&tables, &[4 * PAGE]));
            assert_eq!(result, None, "{prot:?}");
            assert_eq!(mem.0, saved);
        }
    }
    // Future software write-fault flags must fail closed even with a
    // hardware read-only PTE and an otherwise acceptable permission request.
    for flags in [WRITABLE, 1 << 10, 1 << 11, WRITABLE | (1 << 10)] {
        let mut plan = prepare_commit(&mut mem, 0, BASE, PAGE, Protection::isolated(1)).unwrap();
        plan.leaf |= flags;
        assert_eq!(plan.commit_readonly(&tables, &[4 * PAGE]), None);
        assert_eq!(mem.0, saved);
    }
}

#[test]
fn a_wrong_split_cannot_turn_a_data_page_into_a_table_or_publish_a_prefix() {
    let mut mem = Ram(vec![[0; ENTRIES]; 7]);
    let pool = frames(6);
    let snapshot = mem.0.clone();
    for (tables, pages) in [
        (&pool[..2], &pool[2..5]),
        (&pool[..4], &pool[4..5]),
        (&pool[..2], &pool[3..5]),
        (&pool[..4], &pool[4..]),
        (&pool[..3], &pool[3..4]),
        (&pool[..3], &pool[3..]),
    ] {
        let plan = prepare_commit(&mut mem, 0, BASE, 2 * PAGE, Protection::isolated(5)).unwrap();
        assert_eq!(plan.commit_readonly(tables, pages), None);
        assert_eq!(mem.0, snapshot);
    }
}

#[test]
fn malformed_frames_and_table_aliases_leave_the_whole_path_untouched() {
    let mut mem = Ram(vec![[0; ENTRIES]; 8]);
    let root = 6 * PAGE;
    mem.0[7][ENTRIES - 1] = 123;
    let ro = Protection::isolated(1);
    let saved = mem.0.clone();
    for bad in [
        0,
        PAGE,
        2 * PAGE,
        3 * PAGE + 1,
        NO_EXEC | PAGE,
        root,
        7 * PAGE,
        8 * PAGE,
    ] {
        let plan = prepare_commit(&mut mem, root, BASE, 2 * PAGE, ro).unwrap();
        assert_eq!(
            plan.commit_readonly(&[PAGE, 2 * PAGE, bad], &[4 * PAGE, 5 * PAGE]),
            None
        );
        assert_eq!(mem.0, saved);
    }
    let tables = frames(3);
    for bad in [
        0,
        PAGE,
        2 * PAGE,
        3 * PAGE,
        5 * PAGE + 1,
        NO_EXEC | PAGE,
        root,
        8 * PAGE,
    ] {
        let plan = prepare_commit(&mut mem, root, BASE, 2 * PAGE, ro).unwrap();
        assert_eq!(plan.commit_readonly(&tables, &[4 * PAGE, bad]), None);
        assert_eq!(mem.0, saved);
    }
    commit(&mut mem, root, BASE, PAGE, 3, &frames(4)).unwrap();
    let saved = mem.0.clone();
    for bad in [root, PAGE, 2 * PAGE, 3 * PAGE] {
        let plan = prepare_commit(&mut mem, root, BASE + PAGE, 2 * PAGE, ro).unwrap();
        assert_eq!(plan.commit_readonly(&[], &[5 * PAGE, bad]), None);
        assert_eq!(mem.0, saved);
    }
}

#[test]
fn inaccessible_last_table_fails_before_the_first_link() {
    let mut mem = Restricted {
        ram: Ram(vec![[0; ENTRIES]; 5]),
        read_only_from: 3 * PAGE,
    };
    let saved = mem.ram.0.clone();
    let plan = prepare_commit(&mut mem, 0, BASE, PAGE, Protection::isolated(1)).unwrap();
    assert_eq!(plan.commit_readonly(&frames(3), &[4 * PAGE]), None);
    assert_eq!(mem.ram.0, saved);
}
