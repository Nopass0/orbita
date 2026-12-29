use super::*;

#[test]
fn split_accounting_matches_real_batch_timestamps() {
    let mut c = Collector::new(7);
    c.reply(7, 228, true, 101, 105);
    c.reply(7, 39, false, 106, 108);
    c.stopped(7, [100, 110, 113], 2, 6);
    // A page fault or a kill need not have a final trap timestamp.
    c.stopped(7, [200, 0, 209], 0, 0);
    let first = c.finish().unwrap();
    assert_eq!(
        first,
        Totals {
            turns: 1,
            entries: 2,
            clocks: 1,
            identities: 1,
            direct: 1,
            clock_ticks: 4,
            id_ticks: 2,
            entry_ticks: 22,
            trap_ticks: 3
        }
    );
    let mut next = Collector::new(7);
    for n in [96, 201, 228, 229, 39, 102, 104, 107, 108, 186] {
        next.reply(7, n, false, 700, 700);
    }
    next.stopped(7, [699, 700, 710], 10, 0);
    let sum = first.plus(next.finish().unwrap()).unwrap();
    assert_eq!(
        sum,
        Totals {
            turns: 2,
            entries: 3,
            clocks: 5,
            identities: 7,
            direct: 1,
            clock_ticks: 4,
            id_ticks: 2,
            entry_ticks: 33,
            trap_ticks: 13
        }
    );
}

#[test]
fn never_publish_partial_stale_or_impossible_entries() {
    for bad in 0..15 {
        let mut c = Collector::new(if bad == 0 { 0 } else { 7 });
        let mut endpoints = [100, 120, 130];
        let mut count = 1;
        let mut local = 10;
        match bad {
            1 => endpoints[0] = 111,
            2 => endpoints[1] = 119,
            3 => endpoints[1] = 140,
            4 => endpoints[2] = 50,
            5 => count = 0,
            6 => local -= 1,
            7 => local += 1,
            _ => {}
        }
        c.reply(
            if bad == 8 { 8 } else { 7 },
            if bad == 9 { 2 } else { 228 },
            true,
            110,
            if bad == 10 { 109 } else { 120 },
        );
        if bad == 11 {
            c.reply(7, 39, false, 115, 116);
        }
        if bad != 12 {
            c.stopped(if bad == 13 { 8 } else { 7 }, endpoints, count, local);
        }
        if bad == 14 {
            c.reply(7, 39, false, 130, 131);
        }
        assert!(c.finish().is_none(), "{bad}");
    }
}

#[test]
fn reject_wrapping_totals() {
    let max = Totals {
        entry_ticks: u64::MAX,
        ..Default::default()
    };
    assert!(
        max.plus(Totals {
            entry_ticks: 1,
            ..Default::default()
        })
        .is_none()
    );
    let mut c = Collector::new(9);
    c.stopped(9, [0, 0, u64::MAX], 0, 0);
    c.stopped(9, [3, 0, 4], 0, 0);
    assert!(c.finish().is_none());
}
