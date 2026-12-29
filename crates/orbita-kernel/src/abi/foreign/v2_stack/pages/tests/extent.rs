use super::{BLOCK, Gate, Pages, SIZE};

const PAGE: u64 = 4096;
const INITIAL: u64 = 13 * PAGE;
const LOWER: u64 = SIZE - 2 * BLOCK;
const SPLIT: u64 = SIZE - INITIAL;
const FULL: u64 = SIZE / PAGE + 3;

fn plan() -> Pages {
    Pages::for_command(256, FULL).unwrap()
}

#[test]
fn full_budget_short_arguments_and_bounded_scratch() {
    assert_eq!(INITIAL / PAGE + 3, 16);
    assert_eq!(core::mem::size_of::<Pages>(), 16);
    for args in [0, 1, 240, 4096, 4097, BLOCK, BLOCK + 1, SIZE] {
        for free in [0, 1, 15, 16, FULL - 1, FULL, u64::MAX] {
            let bytes = Pages::for_command(args as usize, free).unwrap().bytes();
            let expected = if (1..=4096).contains(&args) && free >= FULL {
                INITIAL
            } else {
                args.max(1).div_ceil(BLOCK) * BLOCK
            };
            assert_eq!(bytes, expected);
        }
    }
    assert!(Pages::for_command(SIZE as usize + 1, FULL).is_none());
    assert!(Pages::for_command(usize::MAX, FULL).is_none());
}

#[test]
fn address_on_each_side_of_shifted_boundary_is_accounted_once() {
    let pages = plan();
    assert_eq!(SPLIT - LOWER, 3 * PAGE);
    assert!(pages.transfer(SPLIT, INITIAL as usize, |_, _| panic!()));
    for offset in [SPLIT, SIZE - BLOCK - 1, SIZE - 1, SIZE, u64::MAX] {
        assert!(!pages.fault(offset, |_, _| panic!()));
    }
    assert!(!pages.transfer(SIZE - 1, 2, |_, _| panic!()));
    assert!(!pages.transfer(u64::MAX, 1, |_, _| panic!()));
    assert_eq!(pages.bytes(), INITIAL);
    assert_eq!(pages.faults(), 0);
    let mut seen = 0;
    let mut publish = |at, len| {
        assert_eq!((at, len), (LOWER, 3 * PAGE));
        seen += 1;
        seen == 2
    };
    assert!(!pages.fault(SPLIT - 1, &mut publish));
    assert_eq!(pages.bytes(), INITIAL);
    assert_eq!(pages.faults(), 0);
    assert!(pages.fault(LOWER, &mut publish));
    assert_eq!(seen, 2);
    assert_eq!(pages.bytes(), 2 * BLOCK);
    assert_eq!(pages.faults(), 1);
    assert!(!pages.fault(SPLIT - 1, |_, _| panic!()));
}

#[test]
fn kernel_copy_cannot_overwrite_initial_suffix_or_repeat_earlier_success() {
    let pages = plan();
    let mut mem = vec![0xad; SIZE as usize];
    mem[SPLIT as usize..].fill(0xc1);
    assert!(pages.fault(LOWER - 1, |at, n| {
        assert_eq!((at, n), (LOWER - BLOCK, BLOCK));
        mem[at as usize..(at + n) as usize].fill(0xef);
        true
    }));
    let mut writes = 0;
    assert!(!pages.transfer(0, SIZE as usize, |at, n| {
        writes += 1;
        if at != 0 {
            assert_eq!((at, n), (LOWER, 3 * PAGE));
            return false;
        }
        assert_eq!(n, LOWER - BLOCK);
        mem[..n as usize].fill(0);
        true
    }));
    assert_eq!(writes, 2);
    assert_eq!(pages.bytes(), SIZE - 3 * PAGE);
    assert!(pages.transfer(0, SIZE as usize, |at, n| {
        assert_eq!((at, n), (LOWER, 3 * PAGE));
        let chunk = &mut mem[at as usize..(at + n) as usize];
        assert!(chunk.iter().all(|v| *v == 0xad));
        chunk.fill(0);
        true
    }));
    assert_eq!(pages.bytes(), SIZE);
    assert_eq!(pages.faults(), 1);
    assert!(mem[SPLIT as usize..].iter().all(|v| *v == 0xc1));
    assert!(
        mem[(LOWER - BLOCK) as usize..LOWER as usize]
            .iter()
            .all(|v| *v == 0xef)
    );
    assert!(pages.transfer(0, SIZE as usize, |_, _| panic!()));
}

#[test]
fn ownership_change_drops_pending_fault_even_at_new_boundary() {
    let gate = Gate::new();
    let first = gate.arm(PAGE).unwrap();
    assert!(gate.capture(PAGE, SPLIT - 1, 6));
    drop(first);
    let second = gate.arm(2 * PAGE).unwrap();
    assert_eq!(second.take(), None);
    assert!(!gate.capture(PAGE, SPLIT - 1, 4));
    assert!(!gate.capture(2 * PAGE, SPLIT - 1, 7));
    assert!(gate.capture(2 * PAGE, SPLIT - 1, 4));
    let pages = plan();
    assert!(pages.fault(second.take().unwrap(), |at, len| (at, len)
        == (LOWER, 3 * PAGE)));
    assert_eq!(pages.bytes(), 2 * BLOCK);
}

#[test]
fn every_page_pair_uses_only_requested_groups_with_top_shifted() {
    // Every first and last logical page of the transfer, down to the guard.
    for first in 0..512 {
        for last in first..512 {
            let pages = plan();
            let at = first * PAGE;
            let end = (last + 1) * PAGE;
            let mut published = None;
            assert!(pages.transfer(at, (end - at) as usize, |a, len| {
                assert!(published.replace(a..a + len).is_none());
                true
            }));
            let expected =
                (at < SPLIT).then(|| at / BLOCK * BLOCK..(end.div_ceil(BLOCK) * BLOCK).min(SPLIT));
            assert_eq!(published, expected);
            assert_eq!(
                pages.bytes(),
                INITIAL + published.map_or(0, |r| r.end - r.start)
            );
        }
    }
}
