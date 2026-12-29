use super::*;
use alloc::string::ToString;

fn event(first: u64, rights: u32) -> Publication {
    Publication {
        first,
        count: 16,
        slot: 1,
        rights,
        fault_ns: 710,
        publish_ns: 11,
    }
}

#[test]
fn anchor_is_never_counted_as_a_neighbor_and_the_report_contains_no_addresses() {
    let mut t = Trace::default();
    t.fault(event(987654, 5), true);
    t.fault(event(567890, 5), false);
    t.fault(
        Publication {
            count: 1,
            slot: 0,
            ..event(121212, 1)
        },
        false,
    );
    t.fault(event(999999, 3), false);
    t.fault(event(111111, 1), true);
    for a in [true, false] {
        for b in [true, false] {
            t.compare(a, b);
        }
    }
    let result = t.finish(|at, _, _| {
        Some((
            match at {
                987654 => 2,
                567890 => 0x8001,
                121212 => 1,
                _ => panic!(),
            },
            0,
        ))
    });
    assert_eq!(result.rx.faults, 2);
    assert_eq!(result.fetches, 1);
    assert_eq!(result.rx.pages, 32);
    assert_eq!(result.rx.inspected, 2);
    assert_eq!(result.rx.neighbors, 30);
    assert_eq!(result.rx.anchors, 1);
    assert_eq!(result.rx.accessed, 2);
    assert_eq!(result.ro.faults, 1);
    assert_eq!(result.ro.neighbors, 0);
    assert_eq!(result.ro.anchors, 1);
    assert_eq!(result.fault_ns, 2130);
    assert_eq!(result.publish_ns, 33);
    assert_eq!(
        (result.compared, result.same_page, result.same_pc),
        (4, 2, 1)
    );
    let line = result.to_string();
    for secret in ["987654", "567890", "121212", "999999", "111111", "32769"] {
        assert!(!line.contains(secret));
    }
}

#[test]
fn group_sizes_only_count_compatible_aligned_contiguous_complete_requests() {
    let mut t = Trace::default();
    for at in [48, 16, 32, 0, 64, 80, 96, 112, 128, 144, 160, 192] {
        t.fault(event(at, if at == 112 { 1 } else { 5 }), false);
    }
    let result = t.finish(|at, _, _| {
        if at == 80 {
            return None;
        }
        Some((
            0,
            if at == 128 {
                1
            } else if at % 64 == 0 {
                4
            } else if at % 32 == 0 {
                2
            } else {
                1
            },
        ))
    });
    assert_eq!((result.full, result.pairs, result.fours), (11, 2, 1));
    assert_eq!((result.sequential2, result.sequential4), (0, 0));
    assert_eq!(result.rx.inspected, 10);
    assert_eq!(result.ro.inspected, 1);
}

#[test]
fn remap_exec_bad_masks_or_lost_ownership_exclude_flags_not_completed_work() {
    let mut t = Trace::default();
    t.fault(event(0, 5), true);
    t.clear();
    t.fault(event(16, 5), true);
    t.invalidate(0, u64::MAX, 2);
    t.fault(event(32, 5), true);
    t.fault(
        Publication {
            count: 1,
            slot: 0,
            ..event(48, 5)
        },
        false,
    );
    t.fault(event(64, 5), false);
    t.fault(event(80, 5), false);
    let base = 4096 * PAGE;
    t.invalidate(base, base + 32 * PAGE - 1, 2);
    let result = t.finish(|at, _, _| match at {
        48 => Some((2, 0)),
        64 => None,
        80 => Some((3, 1)),
        _ => panic!(),
    });
    assert_eq!(result.rx.faults, 6);
    assert_eq!(result.rx.inspected, 1);
    assert_eq!(result.rx.accessed, 1);
}

#[test]
fn a_missing_or_full_buffer_cannot_change_fetched_totals_or_issue_a_read() {
    let mut empty = Trace {
        groups: Vec::new(),
        totals: Touch::default(),
    };
    empty.fault(event(0, 1), false);
    let totals = empty.finish(|_, _, _| panic!());
    assert_eq!((totals.ro.faults, totals.ro.inspected), (1, 0));
    let mut t = Trace::default();
    for k in 0..CAP + 1 {
        t.fault(event(k as u64 * 16, 5), true);
    }
    let totals = t.finish(|_, _, _| Some((u16::MAX, 1)));
    assert_eq!(
        (totals.rx.faults, totals.rx.inspected),
        ((CAP + 1) as u64, CAP as u64)
    );
    assert_eq!(totals.rx.neighbors, totals.rx.accessed);
}

#[test]
fn ordered_requests_distinguish_temporal_locality_from_eventual_coverage() {
    for (requests, expected) in [
        (&[0, 16, 32, 48][..], (2, 1)),
        (&[0, 64, 16, 32, 48][..], (1, 0)),
        (&[48, 32, 16, 0][..], (0, 0)),
    ] {
        let mut trace = Trace::default();
        for &first in requests {
            trace.fault(event(first, 5), true);
        }
        trace.invalidate(4096, 4096 + 64 * PAGE, PAGE);
        let t = trace.finish(|at, _, _| {
            Some((
                2,
                match at {
                    0 => 4,
                    32 => 2,
                    16 | 48 => 1,
                    _ => panic!(),
                },
            ))
        });
        assert_eq!((t.pairs, t.fours), (2, 1));
        assert_eq!((t.sequential2, t.sequential4), expected);
    }
}

#[test]
fn window_counts_agree_with_independent_subranges_for_every_accessed_mask() {
    for mask in 0..=u16::MAX {
        for slot in [0, 7, 8, 15] {
            let anchor = 1u16 << slot;
            let observed = mask | anchor;
            let mut expected = [0u64; 3];
            for (i, width) in [2, 4, 8].iter().enumerate() {
                for j in 0..16 / width {
                    let group = ((1u16 << width) - 1) << (width * j);
                    expected[i] += u64::from(group & observed != 0);
                }
            }
            assert_eq!(windows(mask, anchor), expected);
        }
    }
}

#[test]
fn smaller_groups_exclude_partial_unaligned_unsupported_and_retired_requests() {
    let mut t = Trace::default();
    for at in [0, 16, 32, 48, 64, 80] {
        t.fault(event(at, if at == 16 { 1 } else { 5 }), false);
    }
    t.fault(
        Publication {
            count: 15,
            ..event(96, 5)
        },
        true,
    );
    t.invalidate(4096, 4096 + 80 * PAGE, PAGE);
    let t = t.finish(|at, _, _| match at {
        0 => Some((0, 4)), // the faulting page always counts
        16 => Some((u16::MAX, 1)),
        32 => Some((0x8001, 2)), // one group at either end
        48 => Some((0xffff, 0)),
        64 => None,
        96 => Some((0x7fff, 0)),
        _ => panic!(),
    });
    assert_eq!(t.full, 3);
    assert_eq!(t.windows, [11, 7, 5]);
}
