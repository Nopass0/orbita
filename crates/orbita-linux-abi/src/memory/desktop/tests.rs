use super::*;
use alloc::vec;

const P: usize = PAGE as usize;
const SIZE: u64 = 85 * PAGE;
type Span = (u64, u64, u32, u64, Range<usize>);

fn spans() -> [Span; 3] {
    [
        (0, 34 * PAGE, 5, 64, 64..33 * P + 17),
        (35 * PAGE, 45 * PAGE, 1, 0, 35 * P..79 * P + 29),
        (81 * PAGE, 4 * PAGE, 3, 448, 80 * P + 448..82 * P + 71),
    ]
}

const SPLIT_SIZE: u64 = 89 * PAGE;

fn split() -> [Span; 4] {
    [
        (0, 34 * PAGE, 1, 64, 64..33 * P + 17),
        (35 * PAGE, 45 * PAGE, 5, 320, 34 * P + 320..78 * P + 29),
        (81 * PAGE, 4 * PAGE, 3, 448, 80 * P + 448..82 * P + 71),
        (86 * PAGE, 3 * PAGE, 3, 0, 84 * P..85 * P + 123),
    ]
}

fn source() -> Arc<Vec<u8>> {
    let mut data = vec![0; 1 << 20];
    for (i, page) in data.chunks_mut(P).enumerate() {
        page.fill((i + 1) as u8);
    }
    Arc::new(data)
}

#[test]
fn split_maps_biased_text_and_two_private_writable_ranges() {
    let mut vm = Memory::default();
    let main = source();
    let base = vm.map_desktop(SPLIT_SIZE, main.clone(), split().into_iter()).unwrap();
    assert_eq!(vm.pages.len(), 11);
    assert_eq!(vm.read(base, 64).unwrap(), [0; 64]);
    assert_eq!(vm.read(base + 64, 1).unwrap(), [1]);
    assert_eq!(vm.read(base + 35 * PAGE + 319, 2).unwrap(), [0, 35]);
    assert_eq!(vm.read(base + 79 * PAGE + 28, 2).unwrap(), [79, 0]);
    for hole in [34, 80, 85, 89] {
        assert_eq!(vm.read(base + hole * PAGE, 1), Err(EFAULT));
    }
    let (ro, rx) = (base + 20 * PAGE, base + 42 * PAGE);
    assert!(!vm.fault_primary(ro, 20));
    assert!(vm.fault_primary(ro, 4));
    assert!(vm.fault_primary(rx, 20));
    assert!(!vm.executable_at(ro));
    assert!(vm.executable_at(rx));
    assert!(vm.write(ro, b"x").is_err() && vm.write(rx, b"x").is_err());
    assert_eq!(vm.read(rx, 4).unwrap(), [42; 4]);
    for (page, skip, byte) in [(81, 448, 81), (86, 0, 85)] {
        let rw = base + page * PAGE + skip;
        assert!(!vm.executable_at(rw));
        assert_eq!(vm.read(rw, 4).unwrap(), [byte; 4]);
        vm.write(rw, b"test").unwrap();
        assert_eq!(main[(byte as usize - 1) * P + skip as usize], byte);
    }
    assert_eq!(vm.read(base + 87 * PAGE + 122, 2).unwrap(), [86, 0]);
    assert_eq!(vm.read(base + 88 * PAGE, P).unwrap(), [0; P]);
}

#[test]
fn split_checks_order_extents_and_late_failure_before_publishing() {
    let main = source();
    let mut vm = Memory::default();
    for case in 0..9 {
        let mut plan = split();
        match case {
            0 => plan[0].2 = 5,
            1 => plan[1].2 = 1,
            2 => plan[2].2 = 5,
            3 => plan[3].2 = 7,
            4 => plan[3].0 -= 2 * PAGE,
            5 => plan[3].4.start -= 2 * P,
            6 => plan[1].4.end = 78 * P,
            7 => plan[0].4.end = 33 * P,
            _ => plan[3].4.end += 2 * P,
        }
        assert_eq!(vm.map_desktop(SPLIT_SIZE, main.clone(), plan.into_iter()), Err(EINVAL as u64));
        assert!(vm.pages.is_empty() && vm.areas.is_empty() && !vm.has_primary());
    }
    vm.budget = Some(10);
    assert_eq!(vm.map_desktop(SPLIT_SIZE, main.clone(), split().into_iter()), Err(ENOMEM as u64));
    assert!(vm.pages.is_empty() && vm.areas.is_empty() && !vm.has_primary());
    assert_eq!(Arc::strong_count(&main), 1);
}

#[test]
fn alignment_guard_pages_and_exact_private_edges() {
    let mut vm = Memory::default();
    let main = source();
    let base = vm.map_desktop(SIZE, main.clone(), spans().into_iter()).unwrap();
    assert!(base.is_multiple_of(ALIGN));
    assert_eq!(vm.pages.len(), 7);
    assert_eq!(vm.resident_kib(), 7 * 4);
    for at in [base - PAGE, base + 34 * PAGE, base + 80 * PAGE, base + SIZE] {
        assert_eq!(vm.read(at, 1), Err(EFAULT));
        assert_eq!(vm.write(at, &[1]), Err(EFAULT));
        assert!(!vm.fault_primary(at, 20));
        assert!(!vm.fault_primary(at, 4));
        assert!(!vm.executable_at(at));
        assert_eq!(vm.map(at, PAGE, 3), Err(17));
    }
    assert_eq!(vm.read(base, 64).unwrap(), [0; 64]);
    assert_eq!(vm.read(base + 64, 672).unwrap(), main[64..736]);
    assert_eq!(vm.read(base + 33 * PAGE + 16, 2).unwrap(), [34, 0]);
    assert_eq!(vm.read(base + 79 * PAGE + 28, 2).unwrap(), [80, 0]);
    let rw = base + 81 * PAGE;
    assert_eq!(vm.read(rw, 448).unwrap(), [0; 448]);
    assert_eq!(vm.read(rw + 448, 4).unwrap(), [81; 4]);
    assert_eq!(vm.read(rw + PAGE, 4).unwrap(), [82; 4]);
    assert_eq!(vm.read(rw + 2 * PAGE + 70, 2).unwrap(), [83, 0]);
    assert_eq!(vm.read(rw + 3 * PAGE, P).unwrap(), [0; P]);
    assert!(!vm.executable_at(rw));
    vm.write(rw, b"relocated").unwrap();
    assert_eq!(main[80 * P], 81);
    assert_eq!(vm.pages.len(), 7);
}

#[test]
fn reads_borrow_original_pages_and_never_upgrade_nx_or_write_a_shared_file() {
    let mut vm = Memory::default();
    let main = source();
    let base = vm.map_desktop(SIZE, main.clone(), spans().into_iter()).unwrap();
    let rx = base + 4 * PAGE;
    let ro = base + 36 * PAGE;
    assert_eq!(Arc::strong_count(&main), 2);
    for error in [0, 5, 6, 7, 21, u64::MAX] {
        assert!(!vm.fault_primary(rx, error));
        assert!(!vm.fault_primary(ro, error));
    }
    assert!(vm.prepare_primary_pc(ro).is_err());
    assert!(vm.protect(ro, PAGE, 7).is_err());
    assert_eq!(vm.read(rx, 4).unwrap(), [5; 4]);
    let mut cross = [0; 6];
    vm.copy_out(base + 33 * PAGE - 3, &mut cross).unwrap();
    assert_eq!(cross, [33, 33, 33, 34, 34, 34]);
    assert_eq!(vm.pages.len(), 7);
    assert!(vm.fault_primary(rx, 20));
    assert!(vm.executable_at(rx));
    assert_eq!(vm.pages.len(), 7 + 15);
    assert!(!vm.fault_primary(rx, 20));
    assert!(vm.fault_primary(ro, 4));
    assert_eq!(vm.read(ro, 4).unwrap(), [37; 4]);
    assert!(!vm.executable_at(ro));
    assert!(vm.write(ro, b"x").is_err());
    assert!(vm.write(rx, b"x").is_err());
    vm.release(base - PAGE, SIZE + 2 * PAGE).unwrap();
    assert!(!vm.has_primary());
    assert_eq!(Arc::strong_count(&main), 1);
    assert!(vm.pages.is_empty() && vm.areas.is_empty());
}

#[test]
fn failed_mapping_releases_guards_committed_leaves_and_source_without_touching_a_neighbor() {
    let main = source();
    let mut vm = Memory::default();
    let old = vm.allocate(PAGE, PAGE, 3).unwrap();
    vm.write(old, b"keep").unwrap();
    for n in 0..7 {
        vm.budget = Some(vm.pages.len() + n);
        assert_eq!(vm.map_desktop(SIZE, main.clone(), spans().into_iter()), Err(ENOMEM as u64));
        assert!(!vm.has_primary());
        assert_eq!(Arc::strong_count(&main), 1);
        assert_eq!(vm.read(old, 4).unwrap(), b"keep");
        assert_eq!((vm.areas.len(), vm.pages.len()), (1, 1));
    }
    vm.budget = None;
    let base = vm.map_desktop(SIZE, main.clone(), spans().into_iter()).unwrap();
    assert_eq!(vm.map_desktop(SIZE, main.clone(), spans().into_iter()), Err(EINVAL as u64));
    vm.budget = Some(vm.pages.len() + 1);
    let at = base + 23 * PAGE;
    assert!(vm.fault_primary(at, 20));
    assert_eq!(vm.pages.len(), 1 + 7 + 1);
    assert_eq!(vm.read(at, 2).unwrap(), [24; 2]);
    assert!(!vm.fault_primary(at + PAGE, 20));
    assert_eq!(vm.read(old, 4).unwrap(), b"keep");
}

#[test]
fn private_permissions_and_fork_never_redirect_the_parent_to_child_bytes() {
    let mut vm = Memory::default();
    let main = source();
    let base = vm.map_desktop(SIZE, main.clone(), spans().into_iter()).unwrap();
    let ro = base + 42 * PAGE;
    let rx = base + 12 * PAGE;
    let rw = base + 81 * PAGE;
    let mut child = vm.fork(1).unwrap();
    assert!(!child.fault_primary(ro, 4));
    vm.exchange(&mut child).unwrap();
    assert!(vm.protect(rx, PAGE, 7).is_err());
    vm.protect(ro, PAGE, 3).unwrap();
    vm.write(ro, b"C").unwrap();
    assert!(!vm.executable_at(ro));
    vm.write(rw, b"W").unwrap();
    vm.release(rx, PAGE).unwrap();
    vm.map(rx, PAGE, 3).unwrap();
    vm.write(rx, b"M").unwrap();
    assert!(!vm.fault_primary(rx, 20));
    assert_eq!(vm.read(rx, 1).unwrap(), b"M");
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(vm.read(rx, 2).unwrap(), [13; 2]);
    assert_eq!(vm.read(ro, 2).unwrap(), [43; 2]);
    assert_eq!(vm.read(rw, 2).unwrap(), [0; 2]);
    assert_eq!(main[42 * P], 43);
    assert!(vm.write(ro, b"!").is_err());
    vm.exchange(&mut child).unwrap();
    assert_eq!(vm.read(ro, 1).unwrap(), b"C");
}

#[test]
fn invalid_span_plans_fail_before_reserving_virtual_or_physical_pages() {
    let main = source();
    let mut vm = Memory::default();
    let mut check = |n, plan: [Span; 3]| {
        assert_eq!(vm.map_desktop(n, main.clone(), plan.into_iter()), Err(EINVAL as u64));
        assert!(vm.pages.is_empty() && vm.areas.is_empty() && !vm.has_primary());
        assert_eq!(Arc::strong_count(&main), 1);
    };
    for bad_size in [0, SIZE - 1, SIZE + PAGE, u64::MAX] {
        check(bad_size, spans());
    }
    for (i, field, value) in [
        (0, 0, 1), (0, 1, 0), (0, 2, 7), (0, 3, 0), (0, 4, 0), (0, 5, 35 * PAGE),
        (1, 0, PAGE), (1, 0, u64::MAX), (1, 2, 5), (1, 3, 1), (1, 4, 32 * PAGE),
        (2, 0, 76 * PAGE), (2, 1, u64::MAX), (2, 2, 5), (2, 3, PAGE),
        (2, 4, 83 * PAGE), (2, 5, 1 << 30),
    ] {
        let mut plan = spans();
        let span = &mut plan[i];
        match field {
            0 => span.0 = value,
            1 => span.1 = value,
            2 => span.2 = value as u32,
            3 => span.3 = value,
            4 => span.4.start = value as usize,
            _ => span.4.end = value as usize,
        }
        check(SIZE, plan);
    }
    assert!(vm.map_desktop(SIZE, main, spans().into_iter().take(2)).is_err());
    assert!(vm.map_desktop(SIZE, Arc::new(vec![0; P]), spans().into_iter()).is_err());
}

#[test]
fn hardware_visitor_borrows_only_initialized_pages_from_the_original_version() {
    let file = source();
    let snapshot = Snapshot {
        source: Version::Resident(file.clone()),
        #[cfg(feature = "launch-groups")]
        groups: Default::default(),
        extents: vec![Extent { pages: P..4 * P, start: 5 * P, rights: 1 }],
    };
    let range = 2 * P..4 * P;
    let result = snapshot.visit_primary("", range.clone(), &mut |data| {
        assert!(core::ptr::eq(data, &file[6 * P..8 * P]));
        Ok(2)
    });
    assert_eq!(result, Ok(Some(2)));
    assert_eq!(snapshot.load("", range, Some(1)), Err(EFAULT));
    for outside in [0..P, P..P, 3 * P..5 * P, 4 * P..5 * P] {
        assert_eq!(snapshot.visit_primary("", outside, &mut |_| panic!()), Err(EFAULT));
    }
}

#[test]
fn a_large_unconverted_source_keeps_its_full_read_only_pages_uncommitted() {
    const MIB: u64 = 1 << 20;
    let mut vm = Memory::default();
    // Force initial placement to succeed with fewer physical frames than
    // a single 64 KiB fault cluster. The file itself is a private fixture.
    vm.budget = Some(5);
    let file = Arc::new(vec![0x5a; (12 * MIB) as usize]);
    let rows = [
        (0, 8 * MIB, 5, 64, 64..(8 * MIB) as usize),
        (8 * MIB, 3 * MIB, 1, 0, (8 * MIB) as usize..(11 * MIB) as usize),
        (11 * MIB + PAGE, 2 * PAGE, 3, 0, (11 * MIB) as usize..(11 * MIB + PAGE) as usize),
    ];
    let base = vm.map_desktop(11 * MIB + 3 * PAGE, file.clone(), rows.into_iter()).unwrap();
    assert_eq!(vm.resident_kib(), 12);
    assert_eq!(vm.pages.len(), 3);
    assert_eq!(vm.read(base, 64).unwrap(), [0; 64]);
    assert_eq!(vm.read(base + 64, 4).unwrap(), [0x5a; 4]);
    assert!(vm.fault_primary(base + 5 * MIB + 7, 20));
    assert!(vm.fault_primary(base + 10 * MIB + 7, 4));
    assert_eq!(vm.resident_kib(), 20);
    assert!(!vm.fault_primary(base + 6 * MIB + 7, 20));
    assert_eq!(vm.read(base + 6 * MIB, 4).unwrap(), [0x5a; 4]);
    assert_eq!(vm.resident_kib(), 20);
}

#[cfg(feature = "source-desktop-disk")]
mod file;
