use super::*;

fn rx_pages() -> usize {
    if cfg!(feature = "source-rx32") { 8 } else { 16 }
}

#[test]
fn only_the_original_file_rx_group_shrinks_and_a_neighbor_misses_once() {
    let raw = Synthetic::new(279_234_536);
    let mut vm = Memory::default();
    let base = vm
        .map_desktop_file(SIZE, raw.clone(), spans().into_iter())
        .unwrap();
    let (calls, bytes) = raw.totals();
    let rx = base + 20 * PAGE;
    let ro = base + 52 * PAGE;
    let resident = vm.pages.len();
    let width = rx_pages();
    // A non-hardware copy reads exactly the requested bytes. It cannot
    // install a leaf or license a later execute access to data.
    assert_eq!(vm.read(rx + 5, 4).unwrap(), [21; 4]);
    assert_eq!(vm.pages.len(), resident);
    assert_eq!(raw.totals(), (calls + 1, bytes + 4));
    assert!(!vm.fault_primary(rx, 6));
    assert!(!vm.fault_primary(ro, 20));
    assert!(vm.fault_primary(rx, 20));
    assert_eq!(vm.pages.len(), resident + width);
    assert_eq!(raw.totals(), (calls + 2, bytes + 4 + width * P));
    assert!(vm.executable_at(base + 16 * PAGE));
    assert!(vm.executable_at(base + 23 * PAGE));
    assert!(!vm.fault_primary(base + 23 * PAGE, 20));
    let next = base + 24 * PAGE;
    assert_eq!(vm.executable_at(next), width == 16);
    assert_eq!(vm.fault_primary(next, 4), width == 8);
    assert!(!vm.fault_primary(next, 20));
    assert!(vm.fault_primary(ro, 4));
    assert_eq!(
        raw.totals(),
        (calls + 2 + 16 / width, bytes + 4 + 2 * CHUNK)
    );
    assert_eq!(vm.pages.len(), resident + 32);
    assert_eq!(vm.read(base + 63 * PAGE, 1).unwrap(), [64]);
    assert!(!vm.executable_at(ro));
    assert!(vm.write(ro, b"x").is_err());
    assert!(vm.write(rx, b"x").is_err());
}

#[test]
fn biased_four_span_file_respects_a_hole_after_the_first_fault() {
    let raw = Synthetic::new(307_981_736);
    let mut vm = Memory::default();
    let base = vm
        .map_desktop_file(SPLIT_SIZE, raw.clone(), split().into_iter())
        .unwrap();
    let (calls, bytes) = raw.totals();
    let hole = base + 46 * PAGE;
    vm.release(hole, PAGE).unwrap();
    assert!(!vm.fault_primary(hole, 20));
    assert!(!vm.fault_primary(base + 20 * PAGE, 20));
    assert_eq!(raw.totals(), (calls, bytes));
    assert!(vm.fault_primary(base + 42 * PAGE, 20));
    let count = if rx_pages() == 8 { 6 } else { 10 };
    assert_eq!(raw.totals(), (calls + 1, bytes + count * P));
    assert_eq!(vm.read(base + 42 * PAGE, 4).unwrap(), [42; 4]);
    assert!(!vm.executable_at(hole));
    assert_eq!(vm.read(hole, 1), Err(EFAULT));
    assert!(vm.fault_primary(base + 47 * PAGE, 20));
    assert_eq!(raw.totals(), (calls + 2, bytes + (count + 1) * P));
    assert!(vm.fault_primary(base + 20 * PAGE, 4));
    assert_eq!(raw.totals(), (calls + 3, bytes + (count + 1) * P + CHUNK));
}

#[cfg(feature = "source-rx32")]
#[test]
fn second_half_does_not_run_after_a_short_read_or_owner_change() {
    for fault in 0..3 {
        let raw = Synthetic::new(2 << 20);
        let mut vm = Memory::default();
        let base = vm
            .map_desktop_file(SIZE, raw.clone(), spans().into_iter())
            .unwrap();
        assert!(vm.fault_primary(base + 20 * PAGE, 20));
        let count = vm.pages.len();
        let at = base + 24 * PAGE;
        assert!(!vm.executable_at(at));
        let (calls, _) = raw.totals();
        let fail = match fault {
            0 => &raw.fail,
            1 => &raw.short,
            _ => &raw.switch,
        };
        fail.store(calls + 1, Ordering::Relaxed);
        assert!(!vm.fault_primary(at, 20));
        assert_eq!(vm.pages.len(), count);
        assert!(!vm.executable_at(at));
        TEST_ROOT.set(Some(4096));
        assert!(!vm.fault_primary(at, 20));
        assert_eq!(raw.totals().0, calls + 1);
    }
}

#[cfg(feature = "launch-groups")]
#[test]
fn committed_pages_are_distinct_from_requested_file_bytes() {
    let mut resident = Memory::default();
    resident
        .map_desktop(SIZE, source(), spans().into_iter())
        .unwrap();
    assert!(resident.group_probe().is_none());

    let raw = Synthetic::new(2 << 20);
    let mut vm = Memory::default();
    let base = vm
        .map_desktop_file(SIZE, raw.clone(), spans().into_iter())
        .unwrap();
    let (calls, bytes) = raw.totals();
    vm.group_probe().unwrap().begin();
    vm.budget = Some(vm.pages.len() + 1);
    assert!(vm.fault_primary(base + 20 * PAGE, 20));
    vm.budget = None;
    assert!(vm.fault_primary(base + 52 * PAGE, 4));
    let report = vm.group_probe().unwrap().finish().unwrap();
    let row = alloc::format!("{report}");
    let group = rx_pages() * P;
    assert!(row.starts_with(&alloc::format!(
        "rx_limit={group} rx_reads=1 rx_bytes={group} rx_max={group} rx_pages=1 r_reads=1 r_bytes=65536 r_max=65536 r_pages=16 "
    )));
    assert_eq!(raw.totals(), (calls + 2, bytes + group + CHUNK));
    assert!(vm.group_probe().unwrap().finish().is_none());
}
