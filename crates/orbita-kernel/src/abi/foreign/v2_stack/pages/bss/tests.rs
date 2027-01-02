use super::*;

const IMAGE: u64 = 80 << 39;
const GATES: u64 = IMAGE + 4 * SIZE;
const ROOT: u64 = 4 * PAGE;
const BASE: u64 = IMAGE + 5 * PAGE;

fn plan(base: u64, bytes: u64) -> Option<Bss> {
    Bss::section(IMAGE..GATES, base, bytes, 3, 0, 0)
}

#[test]
fn eligible_groups_require_a_pure_private_zero_section() {
    for (base, bytes) in [
        (0, SIZE),
        (IMAGE - PAGE, SIZE),
        (BASE + 1, SIZE),
        (BASE, SIZE - 1),
        (BASE, BLOCK),
        (BASE, 2 * BLOCK - PAGE),
        (IMAGE + SIZE - PAGE, SIZE),
        (GATES - BLOCK, 2 * BLOCK),
        (u64::MAX - PAGE + 1, SIZE),
    ] {
        assert!(plan(base, bytes).is_none());
    }
    for (rights, prefix, data) in [
        (0, 0, 0),
        (1, 0, 0),
        (2, 0, 0),
        (5, 0, 0),
        (7, 0, 0),
        (3, 1, 0),
        (3, 0, 1),
    ] {
        assert!(Bss::section(IMAGE..GATES, BASE, SIZE, rights, prefix, data).is_none());
    }
    let small = plan(BASE, 2 * BLOCK).unwrap();
    assert_eq!(small.span(), 2 * BLOCK);
    assert_eq!(small.profile(), (2 * BLOCK, 0, 0, 0));
}

#[test]
fn unaligned_first_table_keeps_the_remaining_suffix_eager() {
    let data = plan(BASE, SIZE).unwrap();
    assert_eq!(data.span(), 63 * BLOCK);
    assert_eq!(data.skip(BASE), SIZE - BLOCK);
    assert_eq!(data.skip(IMAGE), 0);
    assert_eq!(data.skip(BASE + PAGE), 0);
    assert_eq!(data.profile(), (SIZE, BLOCK, BLOCK, 0));
    let mut writes = Vec::new();
    assert!(data.fault(0, |at, n| {
        writes.push((at, n));
        true
    }));
    assert!(data.fault(data.span() - 1, |at, n| {
        writes.push((at, n));
        true
    }));
    assert_eq!(writes, [(BASE, BLOCK), (BASE + 62 * BLOCK, BLOCK)]);
    assert_eq!(data.profile(), (SIZE, BLOCK, 3 * BLOCK, 2));
    assert!(!data.fault(data.span(), |_, _| panic!()));
    assert!(!data.fault(u64::MAX, |_, _| panic!()));
    assert!(!data.fault(BLOCK - 1, |_, _| panic!()));
    assert_eq!(data.profile(), (SIZE, BLOCK, 3 * BLOCK, 2));
}

#[test]
fn a_kernel_transfer_prepares_only_its_intersection_before_returning() {
    let data = plan(BASE, SIZE).unwrap();
    for (at, len) in [
        (BASE, 0),
        (BASE - 1, 1),
        (BASE + data.span(), BLOCK),
        (BASE + SIZE, 1),
    ] {
        assert!(data.transfer(at, len as usize, |_, _| panic!()));
    }
    assert!(!data.transfer(BASE, usize::MAX, |_, _| panic!()));
    let mut slots = Vec::new();
    assert!(data.transfer(BASE - 8, 9, |at, n| {
        slots.push((at, n));
        true
    }));
    assert!(
        data.transfer(BASE + BLOCK - 1, BLOCK as usize + 2, |at, n| {
            slots.push((at, n));
            true
        })
    );
    assert!(data.transfer(BASE + data.span() - 1, 16, |at, n| {
        slots.push((at, n));
        true
    }));
    assert_eq!(
        slots,
        [
            (BASE, BLOCK),
            (BASE + BLOCK, 2 * BLOCK),
            (BASE + 62 * BLOCK, BLOCK)
        ]
    );
    assert_eq!(data.profile(), (SIZE, BLOCK, 5 * BLOCK, 0));
    assert!(data.transfer(BASE, 3 * BLOCK as usize, |_, _| panic!()));
    assert!(!data.fault(2 * BLOCK, |_, _| panic!()));
}

#[test]
fn a_failed_publication_is_retried_without_replacing_a_live_page() {
    let data = plan(IMAGE, SIZE).unwrap();
    assert!(!data.fault(0, |_, _| false));
    assert_eq!(data.profile(), (SIZE, 0, 0, 0));
    assert!(data.fault(BLOCK, |_, _| true));
    let mut attempts = Vec::new();
    assert!(!data.transfer(IMAGE, SIZE as usize, |at, n| {
        attempts.push((at, n));
        at == IMAGE
    }));
    assert_eq!(attempts, [(IMAGE, BLOCK), (IMAGE + 2 * BLOCK, 62 * BLOCK)]);
    assert_eq!(data.profile(), (SIZE, 0, 2 * BLOCK, 1));
    assert!(data.transfer(IMAGE, SIZE as usize, |at, n| {
        assert_eq!((at, n), (IMAGE + 2 * BLOCK, 62 * BLOCK));
        true
    }));
    assert_eq!(data.profile(), (SIZE, 0, SIZE, 1));
    assert!(data.transfer(IMAGE, SIZE as usize, |_, _| panic!()));
}

#[test]
fn every_page_offset_stays_within_one_table_and_inside_the_section() {
    for i in 0..SIZE / PAGE {
        let base = IMAGE + i * PAGE;
        let Some(data) = plan(base, 2 * SIZE) else {
            assert!(SIZE - i * PAGE < 2 * BLOCK);
            continue;
        };
        let mut count = 0;
        assert!(data.transfer(base, 2 * SIZE as usize, |at, n| {
            assert_eq!(at, base);
            assert_eq!(n, data.span());
            assert!(n.is_multiple_of(BLOCK));
            assert!(at + n <= IMAGE + SIZE);
            assert!(at + n + BLOCK > IMAGE + SIZE);
            count += 1;
            true
        }));
        assert_eq!(count, 1);
        let (full, eager, total, faults) = data.profile();
        assert_eq!(full, 2 * SIZE);
        assert_eq!(eager, full - data.span());
        assert_eq!(total, full);
        assert_eq!(faults, 0);
    }
}

#[test]
fn stack_and_bss_handoff_accept_one_current_owner_and_only_user_data_faults() {
    let gate = Gate::new();
    let data = plan(BASE, SIZE).unwrap();
    assert!(!gate.capture_bss(ROOT, BASE, 4));
    {
        let ticket = gate.arm(ROOT).unwrap();
        assert!(!gate.capture_bss(ROOT, BASE, 4));
        ticket.bind_bss(&data);
        for (root, at, error) in [
            (0, BASE, 4),
            (ROOT + PAGE, BASE, 4),
            (ROOT, BASE - 1, 4),
            (ROOT, BASE + data.span(), 6),
            (ROOT, u64::MAX, 4),
            (ROOT, BASE, 0),
            (ROOT, BASE, 2),
            (ROOT, BASE, 5),
            (ROOT, BASE, 7),
            (ROOT, BASE, 20),
            (ROOT, BASE, 22),
        ] {
            assert!(!gate.capture_bss(root, at, error));
            assert_eq!(ticket.take(), None);
        }
        assert!(gate.capture_bss(ROOT, BASE, 4));
        assert!(!gate.capture(ROOT, 0, 6));
        assert!(!gate.capture_bss(ROOT, BASE + 1, 6));
        assert_eq!(ticket.take(), Some(SIZE));
        assert!(gate.capture(ROOT, SIZE - 1, 4));
        assert!(!gate.capture_bss(ROOT, BASE, 4));
        assert_eq!(ticket.take(), Some(SIZE - 1));
        assert!(gate.capture_bss(ROOT, BASE + data.span() - 1, 6));
        assert_eq!(ticket.take(), Some(SIZE + data.span() - 1));
        assert!(!gate.capture(ROOT, SIZE, 4));
        assert!(gate.capture_bss(ROOT, BASE, 4));
    }
    let ticket = gate.arm(ROOT).unwrap();
    assert!(!gate.capture_bss(ROOT, BASE, 4));
    assert_eq!(ticket.take(), None);
    assert!(gate.capture(ROOT, 0, 6));
    assert_eq!(ticket.take(), Some(0));
}
