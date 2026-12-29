use super::{BLOCK, Gate, Pages, SIZE};

#[test]
fn arguments_are_rounded_up_from_the_high_end() {
    for (n, groups) in [(0, 1), (1, 1), (BLOCK, 1), (BLOCK + 1, 2), (SIZE, 64)] {
        let pages = Pages::new(n as usize).unwrap();
        assert_eq!(pages.bytes(), groups * BLOCK);
        assert!(pages.transfer(SIZE - n, n as usize, |_, _| panic!()));
        assert!(!pages.fault(SIZE - 1, |_, _| panic!()));
        assert_eq!(pages.faults(), 0);
    }
    assert!(Pages::new(SIZE as usize + 1).is_none());
    assert!(Pages::new(usize::MAX).is_none());
}

#[test]
fn first_reads_and_copyouts_populate_only_the_requested_holes() {
    let pages = Pages::new(21).unwrap();
    let mut memory = vec![0xcc; SIZE as usize];
    memory[(SIZE - BLOCK) as usize..].fill(0);
    let zeros = |memory: &mut [u8], at: u64, n: u64| {
        let group = &mut memory[at as usize..(at + n) as usize];
        assert!(group.iter().all(|b| *b == 0xcc));
        group.fill(0);
        true
    };
    // A short copy crosses a group boundary, entirely away from the top.
    let at = 3 * BLOCK - 8;
    assert!(pages.transfer(at, 32, |a, n| zeros(&mut memory, a, n)));
    assert!(
        memory[at as usize..at as usize + 32]
            .iter()
            .all(|b| *b == 0)
    );
    memory[at as usize..at as usize + 32].fill(17);
    assert_eq!(pages.bytes(), 3 * BLOCK);
    assert_eq!(pages.faults(), 0);
    assert!(pages.fault(0, |a, n| zeros(&mut memory, a, n)));
    assert_eq!(pages.bytes(), 4 * BLOCK);
    assert_eq!(pages.faults(), 1);
    assert_eq!(memory[BLOCK as usize], 0xcc);
    assert!(pages.transfer(0, SIZE as usize, |a, n| zeros(&mut memory, a, n)));
    assert_eq!(pages.bytes(), SIZE);
    assert_eq!(&memory[at as usize..at as usize + 32], &[17; 32]);
    assert_eq!(
        memory.iter().filter(|b| **b == 0).count(),
        SIZE as usize - 32
    );
    assert!(!pages.fault(0, |_, _| panic!()));
}

#[test]
fn failed_growth_can_retry_without_erasing_an_older_group() {
    let pages = Pages::new(0).unwrap();
    assert!(!pages.fault(2 * BLOCK, |_, _| false));
    assert_eq!(pages.bytes(), BLOCK);
    assert_eq!(pages.faults(), 0);
    assert!(pages.fault(2 * BLOCK, |_, _| true));
    let mut calls = Vec::new();
    assert!(!pages.transfer(0, 5 * BLOCK as usize, |at, len| {
        calls.push((at, len));
        at == 0
    }));
    assert_eq!(calls, [(0, 2 * BLOCK), (3 * BLOCK, 2 * BLOCK)]);
    assert_eq!(pages.bytes(), 4 * BLOCK);
    assert!(pages.transfer(0, 5 * BLOCK as usize, |at, len| {
        assert_eq!((at, len), (3 * BLOCK, 2 * BLOCK));
        true
    }));
    assert_eq!(pages.bytes(), 6 * BLOCK);
    assert_eq!(pages.faults(), 1);
}

#[test]
fn guard_access_and_wrapping_transfers_never_allocate() {
    let pages = Pages::new(1).unwrap();
    for (at, len) in [(SIZE, 1), (SIZE - 1, 2), (u64::MAX, 2), (1, usize::MAX)] {
        assert!(!pages.transfer(at, len, |_, _| panic!()));
    }
    assert!(pages.transfer(SIZE, 0, |_, _| panic!()));
    assert!(pages.transfer(BLOCK, 0, |_, _| panic!()));
    assert!(!pages.fault(SIZE, |_, _| panic!()));
    assert_eq!(pages.bytes(), BLOCK);
}

#[test]
fn faults_require_one_owner_and_only_user_data_misses() {
    let gate = Gate::new();
    let root = 4096;
    assert!(gate.arm(0).is_none());
    assert!(gate.arm(root + 1).is_none());
    assert!(!gate.capture(root, 0, 4));
    {
        let ticket = gate.arm(root).unwrap();
        assert!(gate.arm(root * 2).is_none());
        assert!(!gate.capture(root * 2, 0, 4));
        assert!(!gate.capture(root, SIZE, 6));
        assert!(!gate.capture(root, u64::MAX, 6));
        for error in 0..=255 {
            if !matches!(error, 4 | 6) {
                assert!(!gate.capture(root, 0, error));
            }
        }
        assert_eq!(ticket.take(), None);
        assert!(gate.capture(root, 0, 4));
        assert!(!gate.capture(root, 1, 6));
        assert_eq!(ticket.take(), Some(0));
        assert_eq!(ticket.take(), None);
        assert!(gate.capture(root, SIZE - 1, 6));
    }
    assert!(!gate.capture(root, 0, 6));
    let next = gate.arm(root * 2).unwrap();
    assert_eq!(next.take(), None);
    assert!(!gate.capture(root, 0, 4));
    assert!(gate.capture(root * 2, BLOCK, 6));
    assert_eq!(next.take(), Some(BLOCK));
}

#[test]
fn all_group_spans_match_byte_coverage_with_scattered_existing_pages() {
    for start in 0..64u64 {
        for end in start..64 {
            let pages = Pages::new(1).unwrap();
            let mut ledger = [false; 64];
            ledger[63] = true;
            for index in (1..63).step_by(5) {
                assert!(pages.fault(index * BLOCK, |_, _| true));
                ledger[index as usize] = true;
            }
            let mut expected = ledger;
            expected[start as usize..=end as usize].fill(true);
            assert!(pages.transfer(
                start * BLOCK + 1,
                ((end - start + 1) * BLOCK - 2) as usize,
                |at, size| {
                    assert_eq!(at % BLOCK, 0);
                    assert_eq!(size % BLOCK, 0);
                    for slot in &mut ledger[(at / BLOCK) as usize..((at + size) / BLOCK) as usize] {
                        assert!(!*slot);
                        *slot = true;
                    }
                    true
                }
            ));
            assert_eq!(ledger, expected);
            assert_eq!(
                pages.bytes(),
                ledger.iter().filter(|v| **v).count() as u64 * BLOCK
            );
        }
    }
}

#[cfg(feature = "test-v2-stack-extent")]
#[path = "tests/extent.rs"]
mod extent;
