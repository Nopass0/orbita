use super::*;
use alloc::vec::Vec;

fn ok(_: Change, _: u64, len: u64, rights: u64) -> bool {
    assert!(len.is_multiple_of(PAGE) && (1..=2 << 20).contains(&len));
    assert!(rights <= 3);
    true
}

#[test]
fn glibc_startup_only_commits_the_needed_data_pages() {
    let mut heap = Heap::default();
    let mut seen = Vec::new();
    // Static x64 glibc startup, offsets relative to the first brk(0).
    let mut current = BRK;
    for offset in [0, 0x1d40, 0, 0x22d40, 0x23000] {
        let arg = if offset == 0 { 0 } else { BRK + offset };
        let value = heap.syscall(12, [arg; 6], |op, at, len, rights| {
            seen.push((op, at, len, rights));
            true
        });
        if offset != 0 {
            current = arg;
        }
        assert_eq!(value, current);
    }
    assert_eq!(
        seen,
        [
            (Change::Commit, BRK, 2 * PAGE, 3),
            (Change::Commit, BRK + 2 * PAGE, 33 * PAGE, 3)
        ]
    );
    assert!(!heap.allows(BRK - 1, 1, false));
    assert!(heap.allows(BRK, 35 * PAGE as usize, true));
    assert!(!heap.allows(BRK + 35 * PAGE, 1, false));
    #[cfg(feature = "brk-profile")]
    {
        let (pages, bytes, capacity) = heap.ledger_usage();
        assert_eq!(pages, 35);
        assert_eq!(
            bytes,
            if cfg!(feature = "split-brk") {
                35
            } else {
                MAX_ANON + 35
            }
        );
        assert!(capacity >= bytes);
        #[cfg(feature = "split-brk")]
        assert!(capacity < MAX_ANON);
    }
}

#[test]
fn a_contiguous_request_across_brk_keeps_one_backend_operation_and_both_rights() {
    let mut heap = Heap::default();
    let low = BRK - PAGE;
    assert_eq!(heap.syscall(12, [BRK + 2 * PAGE; 6], ok), BRK + 2 * PAGE);
    // Missing lower page must stop the full request before any side effect.
    assert_eq!(
        heap.syscall(10, [low, 2 * PAGE, 1, 0, 0, 0], |_, _, _, _| panic!()),
        NO_MEMORY
    );
    assert_eq!(
        heap.syscall(28, [low, 2 * PAGE, 4, 0, 0, 0], |_, _, _, _| panic!()),
        NO_MEMORY
    );
    assert!(heap.allows(BRK, PAGE as usize, true));
    assert_eq!(heap.syscall(9, [low, PAGE, 3, 0x100022, 0, 0], ok), low);
    assert!(heap.allows(BRK - 1, 2, true));
    let mut seen = Vec::new();
    assert_eq!(
        heap.syscall(28, [low, 2 * PAGE, 4, 0, 0, 0], |op, at, n, p| {
            seen.push((op, at, n, p));
            true
        }),
        0
    );
    assert_eq!(
        heap.syscall(10, [low, 2 * PAGE, 1, 0, 0, 0], |op, at, n, p| {
            seen.push((op, at, n, p));
            true
        }),
        0
    );
    assert_eq!(
        seen,
        [
            (Change::Clear, low, 2 * PAGE, 0),
            (Change::Protect, low, 2 * PAGE, 1)
        ]
    );
    assert!(heap.allows(BRK - 1, 2, false));
    assert!(!heap.allows(BRK - 1, 2, true));
    assert!(heap.allows(BRK + PAGE, 1, true));
    assert_eq!(heap.syscall(10, [BRK, PAGE, 3, 0, 0, 0], ok), 0);
    assert!(heap.allows(BRK, 1, true));
    assert!(!heap.allows(low, 1, true));
    assert_eq!(
        heap.syscall(28, [low, 2 * PAGE, 4, 0, 0, 0], |_, _, _, _| panic!()),
        DENIED
    );
    assert_eq!(
        heap.syscall(10, [low, 2 * PAGE, 5, 0, 0, 0], |_, _, _, _| panic!()),
        DENIED
    );
    assert_eq!(
        heap.syscall(11, [low, 2 * PAGE, 0, 0, 0, 0], |_, _, _, _| panic!()),
        INVALID
    );
}

#[test]
fn growth_rollback_reuses_only_released_pages_and_never_overlaps_mmap() {
    for can_release in [true, false] {
        let mut heap = Heap::default();
        assert_eq!(heap.syscall(9, [0, PAGE, 1, 0x22, 0, 0], ok), BASE);
        let two = CHUNK_PAGES as u64 * PAGE;
        let mut seen = Vec::new();
        assert_eq!(
            heap.syscall(12, [BRK + two + 1; 6], |op, at, n, p| {
                seen.push((op, at, n, p));
                at == BRK && (op != Change::Release || can_release)
            }),
            BRK
        );
        assert_eq!(
            seen,
            [
                (Change::Commit, BRK, two, 3),
                (Change::Commit, BRK + two, PAGE, 3),
                (Change::Release, BRK, two, 0)
            ]
        );
        assert_eq!(heap.allows(BRK, two as usize, true), !can_release);
        assert!(!heap.allows(BRK + two, 1, false));
        assert!(heap.allows(BASE, 1, false));
        assert!(!heap.allows(BASE, 1, true));
        assert_eq!(
            heap.syscall(12, [BRK + 1; 6], ok),
            if can_release { BRK + 1 } else { BRK }
        );
        assert_eq!(heap.syscall(9, [0, PAGE, 3, 0x22, 0, 0], ok), BASE + PAGE);
    }
}

#[test]
fn exact_limit_shrink_and_zero_length_checks_keep_original_high_water() {
    let mut heap = Heap::default();
    assert!(!heap.allows(BRK, 0, false));
    assert_eq!(heap.syscall(12, [LIMIT + 1; 6], |_, _, _, _| panic!()), BRK);
    assert_eq!(heap.syscall(12, [LIMIT; 6], ok), LIMIT);
    assert!(heap.allows(LIMIT - 1, 1, true));
    assert!(!heap.allows(LIMIT - 1, 2, false));
    assert!(!heap.allows(BRK, usize::MAX, false));
    assert_eq!(heap.syscall(12, [BRK + 1; 6], ok), BRK + 1);
    assert!(heap.allows(BRK, PAGE as usize, true));
    assert!(!heap.allows(BRK + PAGE, 1, false));
    assert_eq!(heap.syscall(12, [BRK; 6], ok), BRK);
    assert!(!heap.allows(BRK, 1, false));
    assert!(heap.allows(BRK, 0, false));
    assert!(heap.allows(BRK - PAGE, 0, false));
    assert!(!heap.allows(BRK - 1, 0, false));
    assert_eq!(
        heap.syscall(9, [BRK, PAGE, 3, 0x32, 0, 0], |_, _, _, _| panic!()),
        INVALID
    );
}
