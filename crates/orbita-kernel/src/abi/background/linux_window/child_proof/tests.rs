use super::*;

#[test]
fn first_exception_requires_a_presented_exit_of_the_same_owner() {
    let mut p = Probe::default();
    let row = " fault=3/1/2/0/0/5/0/0/0/0 ce=- cf=- recent=- proc=-";
    p.fault(Some(3), Some(3), Some(row), |_| panic!());
    collect(&mut p, 0, 0, 1);
    p.fault(Some(3), Some(3), Some(row), |_| panic!());
    collect(&mut p, 1, 1, 3);
    p.fault(Some(3), Some(4), Some(row), |_| panic!());
    p.fault(Some(4), Some(4), Some(row), |_| panic!());
    p.fault(Some(3), Some(3), None::<&str>, |_| panic!());
    let mut log = String::new();
    p.fault(Some(3), Some(3), Some(row), |s| log.push_str(&s.to_string()));
    assert_eq!(log, alloc::format!("usb-child-fault: pid=3{row}"));
    p.fault(Some(3), Some(3), Some(row), |_| panic!());
}
use alloc::{string::{String, ToString}, vec::Vec};

const ROW: &str = "exec=0 kept=1 code=0 signal=11 threads=2";

fn collect(probe: &mut Probe, now: u64, children: u32, threads: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let rows = core::iter::repeat_n(ROW, children.min(MAX_EXITS) as usize);
    probe.record(Some(3), Some(3), now, (children, threads, rows), |s| lines.push(s.to_string()));
    lines
}

#[test]
fn only_the_same_presented_owner_may_read_the_bounded_history() {
    let mut probe = Probe::default();
    for (presented, active) in [
        (None, None), (None, Some(3)), (Some(3), None),
        (Some(0), Some(0)), (Some(3), Some(4)),
    ] {
        probe.record(presented, active, 1, (1, 3, [ROW].iter()), |_| panic!());
    }
    probe.record(Some(3), Some(3), 1, (2, 3, [ROW].iter()), |_| panic!());
    assert_eq!(collect(&mut probe, 1, 1, 3), [
        "usb-child-exit: pid=3 seq=1 exec=0 kept=1 code=0 signal=11 threads=2",
        "usb-child-summary: pid=3 children=1 threads=3 overflow=0",
    ]);
    probe.record(Some(4), Some(4), 999, (2, 3, [ROW, ROW].iter()), |_| panic!());
    assert!(collect(&mut probe, 999, 1, 3).is_empty());
    assert_eq!(collect(&mut probe, 999, 2, 3), [
        "usb-child-exit: pid=3 seq=2 exec=0 kept=1 code=0 signal=11 threads=2",
        "usb-child-summary: pid=3 children=2 threads=3 overflow=0",
    ]);
}

#[test]
fn no_unchanged_totals_and_no_delay_for_an_exit_between_summaries() {
    let mut probe = Probe::default();
    assert_eq!(collect(&mut probe, 0, 0, 0), [
        "usb-child-summary: pid=3 children=0 threads=0 overflow=0",
    ]);
    assert!(collect(&mut probe, 55, 0, 2).is_empty());
    assert_eq!(collect(&mut probe, 249, 1, 2), [
        "usb-child-exit: pid=3 seq=1 exec=0 kept=1 code=0 signal=11 threads=2",
    ]);
    assert_eq!(collect(&mut probe, 250, 1, 2), [
        "usb-child-summary: pid=3 children=1 threads=2 overflow=0",
    ]);
    assert!(collect(&mut probe, u64::MAX, 1, 2).is_empty());
}

#[test]
fn one_overflow_notice_survives_a_burst_and_all_output_is_limited() {
    let mut probe = Probe::default();
    let mut lines = Vec::new();
    for threads in 0..1000 {
        lines.extend(collect(&mut probe, u64::from(threads) * 250, 0, threads));
    }
    assert_eq!(lines.len(), 15);
    lines.extend(collect(&mut probe, 250000, 32, 1000));
    lines.extend(collect(&mut probe, 250001, 33, 1000));
    assert_eq!(lines.len(), 48);
    assert_eq!(lines[46], "usb-child-exit: pid=3 seq=32 exec=0 kept=1 code=0 signal=11 threads=2");
    assert_eq!(lines[47], "usb-child-summary: pid=3 children=33 threads=1000 overflow=1");
    assert!(collect(&mut probe, u64::MAX, u32::MAX, u32::MAX).is_empty());
}

#[test]
fn a_full_buffer_at_first_presentation_has_explicit_truncation() {
    let mut probe = Probe::default();
    let lines = collect(&mut probe, 7, 900, 999);
    assert_eq!(lines.len(), 33);
    assert_eq!(lines[32], "usb-child-summary: pid=3 children=900 threads=999 overflow=1");
    assert!(collect(&mut probe, 8, 901, 999).is_empty());
    assert_eq!(collect(&mut probe, 257, 901, 999), [
        "usb-child-summary: pid=3 children=901 threads=999 overflow=1",
    ]);
}
