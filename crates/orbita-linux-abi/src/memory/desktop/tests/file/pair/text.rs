//! Fetching beside resident text may combine two transfers. The hint
//! must never authorize a different source, extent, access or owner.
use super::*;

const WIDE: bool = cfg!(all(
    feature = "source-rx128-near",
    not(any(feature = "source-rx32", feature = "launch-groups", feature = "launch-touch"))
));
const NARROW: usize = if cfg!(feature = "source-rx32") { 8 } else { 16 };

fn text(four: bool, fault: usize) -> (Memory, Arc<Raw>, u64) {
    TEST_ROOT.set(Some(4096));
    let raw = Arc::new(Raw { fault, ..Raw::default() });
    let mut vm = Memory::default();
    let (size, spans) = expanded(four, 5, 128);
    let base = vm.map_desktop_file(size, raw.clone(), spans.into_iter()).unwrap();
    assert_eq!(raw.counts().1, 0);
    (vm, raw, base)
}

fn prime(vm: &mut Memory, base: u64, page: u64) {
    for i in (page..page + 16).step_by(NARROW) {
        assert!(vm.fault_primary(base + i * PAGE, 20));
    }
}

#[test]
fn both_directions_and_biased_offsets_use_the_same_final_rx_permissions() {
    for four in [true, false] {
        for (near, page) in [(80, 123), (128, 99)] {
            let (mut vm, raw, base) = text(four, 0);
            prime(&mut vm, base, near);
            let (reads, pairs) = raw.counts();
            assert_eq!(pairs, 0);
            let resident = vm.pages.len();
            let at = base + page * PAGE + 93;
            assert!(vm.fault_primary(at, 20));
            assert_eq!(raw.counts(), (reads + usize::from(!WIDE), usize::from(WIDE)));
            assert_eq!(vm.pages.len(), resident + if WIDE { 32 } else { NARROW });
            for i in 96..128 {
                let addr = base + i * PAGE;
                let expected = WIDE || i / NARROW as u64 == page / NARROW as u64;
                assert_eq!(vm.executable_at(addr), expected);
                if expected {
                    let value = (i + u64::from(!four)) as u8;
                    assert_eq!(vm.read(addr, 1).unwrap(), [value]);
                    assert_eq!(vm.read(addr + PAGE - 1, 1).unwrap(), [value]);
                    assert!(vm.write(addr, b"x").is_err());
                }
            }
            assert!(!vm.fault_primary(at, 20));
            assert_eq!(raw.counts().1, usize::from(WIDE));
        }
    }
}

#[test]
fn only_complete_live_rx_neighbors_and_instruction_fetches_qualify() {
    for case in 0..10 {
        let (mut vm, raw, base) = text(false, 0);
        if case != 0 {
            prime(&mut vm, base, 80);
        }
        let at = base + 104 * PAGE;
        let before = base + 95 * PAGE;
        let right = base + 121 * PAGE;
        match case {
            1 => vm.release(before, PAGE).unwrap(),
            2 => vm.release(base + 80 * PAGE, PAGE).unwrap(),
            3 => vm.protect(before, PAGE, 1).unwrap(),
            4 => {
                vm.protect(before, PAGE, 3).unwrap();
                vm.write(before, b"Z").unwrap();
                vm.protect(before, PAGE, 5).unwrap();
            }
            5 => { vm.advise(base + 80 * PAGE, 16 * PAGE, 10).unwrap(); }
            6 => vm.release(right, PAGE).unwrap(),
            7 => vm.protect(right, PAGE, 3).unwrap(),
            8 => assert_eq!(vm.read(at, 1).unwrap(), [105]),
            _ => {}
        }
        let (small, _) = raw.counts();
        assert!(!vm.fault_primary(at, 6));
        assert!(!vm.fault_primary(at, 21));
        assert_eq!(raw.counts(), (small, 0));
        let resident = vm.pages.len();
        if case == 9 {
            vm.prepare_primary_pc(at).unwrap();
        } else {
            assert!(vm.fault_primary(at, if case == 8 { 4 } else { 20 }));
        }
        assert_eq!(raw.counts(), (small + 1, 0));
        assert_eq!(vm.pages.len(), resident + if case == 9 { 1 } else { NARROW });
        assert!(vm.executable_at(at));
        assert!(!vm.executable_at(right));
    }
}

#[cfg(all(
    feature = "source-rx128-near",
    not(any(feature = "source-rx32", feature = "launch-groups", feature = "launch-touch"))
))]
#[test]
fn after_any_issued_error_the_same_bytes_cannot_be_retried() {
    for fault in 1..=5 {
        let (mut vm, raw, base) = text(false, fault);
        prime(&mut vm, base, 80);
        let at = base + 112 * PAGE;
        let (small, _) = raw.counts();
        let resident = vm.pages.len();
        if fault == 1 {
            // The provider can decline the contiguous command before I/O.
            assert!(vm.fault_primary(at, 20));
            assert_eq!(raw.counts(), (small + 1, 1));
            assert_eq!(vm.pages.len(), resident + 16);
        } else {
            assert!(!vm.fault_primary(at, 20));
            TEST_ROOT.set(Some(4096));
            assert!(!vm.fault_primary(at, 20));
            assert_eq!(raw.counts(), (small, 1));
            assert_eq!(vm.pages.len(), resident);
            assert!(!vm.executable_at(at));
        }
    }
}

#[cfg(all(
    feature = "source-rx128-near",
    not(any(feature = "source-rx32", feature = "launch-groups", feature = "launch-touch"))
))]
#[test]
fn low_memory_maps_only_the_requested_biased_leaf_from_the_same_pair() {
    let (mut vm, raw, base) = text(true, 0);
    prime(&mut vm, base, 128);
    let (small, _) = raw.counts();
    let resident = vm.pages.len();
    vm.budget = Some(resident + 1);
    let at = base + 125 * PAGE;
    assert!(vm.fault_primary(at, 20));
    assert_eq!(raw.counts(), (small, 1));
    assert_eq!(vm.pages.len(), resident + 1);
    assert_eq!(vm.read(at, 1).unwrap(), [125]);
    assert!(vm.executable_at(at));
    assert!(!vm.executable_at(at - PAGE));
    assert!(vm.write(at, b"x").is_err());
    vm.budget = None;
    assert!(vm.fault_primary(at - PAGE, 20));
    assert_eq!(raw.counts(), (small + 1, 1));
}

#[test]
fn resident_versions_and_parked_children_never_borrow_wide_file_access() {
    let (size, spans) = expanded(false, 5, 128);
    let mut vm = Memory::default();
    let base = vm.map_desktop(size, source(), spans.into_iter()).unwrap();
    assert!(vm.fault_primary(base + 80 * PAGE, 20));
    let resident = vm.pages.len();
    assert!(vm.fault_primary(base + 112 * PAGE, 20));
    assert_eq!(vm.pages.len(), resident + 16);

    let (mut vm, raw, base) = text(false, 0);
    prime(&mut vm, base, 80);
    let mut child = vm.fork(1).unwrap();
    let at = base + 112 * PAGE;
    let (reads, _) = raw.counts();
    assert!(!child.fault_primary(at, 20));
    assert_eq!(raw.counts(), (reads, 0));
    vm.exchange(&mut child).unwrap();
    vm.release(at - PAGE, PAGE).unwrap();
    assert!(vm.fault_primary(at, 20));
    assert_eq!(raw.counts(), (reads + 1, 0));
    vm.protect(at, PAGE, 3).unwrap();
    vm.write(at, b"C").unwrap();
    vm.exchange(&mut child).unwrap();
    assert!(vm.fault_primary(at, 20));
    assert_eq!(vm.read(at, 1).unwrap(), [113]);
    assert_eq!(raw.counts().1, usize::from(WIDE));
}

#[test]
fn nine_adjacent_chunks_have_exactly_the_same_byte_count_and_resident_pages() {
    let (mut vm, raw, base) = text(false, 0);
    let (before, _) = raw.counts();
    let resident = vm.pages.len();
    for page in 16..160 {
        let at = base + page * PAGE;
        if !vm.executable_at(at) { assert!(vm.fault_primary(at, 20)); }
        assert_eq!(vm.read(at, 1).unwrap(), [(page + 1) as u8]);
    }
    let (calls, pairs) = raw.counts();
    let small = calls - before;
    assert_eq!(small * NARROW + 32 * pairs, 144);
    assert_eq!(vm.pages.len(), resident + 144);
    assert_eq!((small, pairs), if WIDE { (1, 4) } else { (144 / NARROW, 0) });
}

#[test]
fn a_mismatched_source_extent_is_ineligible_before_io() {
    TEST_ROOT.set(Some(4096));
    let raw = Arc::new(Raw::default());
    let source = Rc::new(DesktopFile::open(raw.clone()).unwrap());
    for (original, current) in [(1, 5), (5, 1), (5, 3), (3, 3)] {
        let snapshot = Snapshot {
            source: Version::File(source.clone()),
            extents: alloc::vec![Extent { pages: 0..2 * CHUNK, start: 0, rights: original }],
            #[cfg(feature = "launch-groups")]
            groups: Default::default(),
        };
        let result = snapshot.visit_primary_window(0..2 * CHUNK, current, &mut |_| panic!("published"));
        assert_eq!(result, Ok(None));
        assert_eq!(raw.counts(), (0, 0));
    }
}
