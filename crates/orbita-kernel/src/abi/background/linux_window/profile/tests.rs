use super::*;

fn admitted() -> Timing {
    let mut t = Timing::compact(5, 7, 11, 16, 33);
    t.queued(2, 23);
    t.checking(34);
    t.opening(47);
    t.mapped(64);
    t
}

#[cfg(feature = "desktop-usb-key-proof")]
#[test]
fn pre_window_samples_are_bounded_and_tied_to_the_mapped_owner() {
    let mut t = admitted();
    let mut samples = Vec::new();
    for turn in 0..=65536 {
        assert_eq!(t.startup_sample(3), None);
        if let Some(n) = t.startup_sample(2) {
            assert_eq!(turn, n);
            samples.push(n);
        }
        t.turn(64 + turn, 65 + turn);
    }
    let mut expected = vec![
        0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 288, 320, 352, 384, 416, 448, 480, 512, 1024, 2048, 4096,
    ];
    if cfg!(feature = "desktop-usb-origin") {
        expected.extend([8192, 16384, 32768]);
    }
    assert_eq!(samples, expected);
}

#[cfg(feature = "desktop-usb-key-proof")]
#[test]
fn pre_window_samples_stop_before_admission_on_failed_timing_and_at_acceptance() {
    let mut t = Timing::disk(0, [1, 2], 3, 1);
    t.queued(2, 4);
    assert_eq!(t.startup_sample(2), None);
    t.checking(5);
    t.opening(6);
    assert_eq!(t.startup_sample(2), None);
    t.mapped(7);
    assert_eq!(t.startup_sample(2), Some(0));
    t.turn(7, 8);
    t.accepted(8);
    assert_eq!(t.startup_sample(2), None);
    let mut invalid = admitted();
    invalid.turn(64, 63);
    assert_eq!(invalid.startup_sample(2), None);
}

#[cfg(feature = "desktop-usb-outcome")]
#[test]
fn failure_receipt_requires_a_running_job_before_frame_acceptance() {
    let mut t = admitted();
    assert_eq!(t.failed_owner(), None);
    t.turn(64, 65);
    assert_eq!(t.failed_owner(), Some(2));
    t.accepted(66);
    assert_eq!(t.failed_owner(), None);
    let mut invalid = admitted();
    invalid.turn(63, 66);
    assert_eq!(invalid.failed_owner(), None);
}

#[test]
fn compact_has_no_archive_and_reports_the_actual_forwarded_ordinal_once() {
    let mut t = admitted();
    t.turn(83, 93);
    t.turn(116, 117);
    t.accepted(120);
    assert_eq!(
        t.presented(2, 3, 126).unwrap().to_string(),
        concat!(
            "usb-open: pid=2 kind=0 system_bytes=33 transfer_us=2 reader_us=4 archive_us=0 system_us=5",
            " job_us=7 queue_us=11 recheck_us=13 open_us=17 turns=2 active_us=11 gap_us=42",
            " snapshot_us=3 accepted_us=115 frame=3 handoff_us=6 submitted_us=121"
        )
    );
    assert!(t.presented(2, 4, 128).is_none());
}

#[test]
fn volume_reports_reader_archive_and_open_separately() {
    let mut t = Timing::disk(100, [120, 230], 232, 51363840);
    t.queued(1, 233);
    t.checking(233);
    t.opening(236);
    t.mapped(237);
    t.turn(237, 238);
    t.accepted(239);
    let receipt = t.presented(1, 1, 245).unwrap().to_string();
    let kind = if cfg!(feature = "desktop-usb-index") {
        2
    } else {
        1
    };
    assert_eq!(
        receipt,
        format!(
            concat!(
                "usb-open: pid=1 kind={} system_bytes=51363840 transfer_us=0 reader_us=20 archive_us=110 system_us=2",
                " job_us=1 queue_us=0 recheck_us=3 open_us=1 turns=1 active_us=1 gap_us=0",
                " snapshot_us=1 accepted_us=139 frame=1 handoff_us=6 submitted_us=145"
            ),
            kind
        )
    );
}

#[test]
fn disjoint_turns_and_zero_duration_boundaries_can_reach_the_clock_limit() {
    let mut t = admitted();
    t.turn(64, u64::MAX - 1);
    t.turn(u64::MAX - 1, u64::MAX);
    t.accepted(u64::MAX);
    let report = t.presented(2, 1, u64::MAX).unwrap().to_string();
    assert!(report.contains(&format!("active_us={} gap_us=0", u64::MAX - 64)));
    assert!(report.ends_with(&format!("submitted_us={}", u64::MAX - 5)));
}

#[test]
fn a_missing_turn_early_presentation_or_wrong_owner_never_yields_a_record() {
    let mut t = admitted();
    t.accepted(74);
    assert!(t.presented(2, 1, 75).is_none());
    let mut t = admitted();
    t.turn(64, 74);
    assert!(t.presented(2, 1, 75).is_none());
    for (owner, frame, now) in [(0, 1, 80), (1, 1, 80), (2, 0, 80), (2, 1, 76)] {
        let mut t = admitted();
        t.turn(64, 74);
        t.accepted(77);
        assert!(t.presented(owner, frame, now).is_none());
        assert!(t.presented(2, 1, 90).is_none());
    }
}

#[test]
fn backwards_missing_or_duplicated_phases_are_rejected() {
    for mut t in [
        Timing::compact(6, 5, 7, 8, 33),
        Timing::compact(5, 6, 7, 8, 0),
        Timing::disk(8, [6, 7], 8, 33),
        Timing::disk(5, [7, 6], 8, 33),
        Timing::disk(5, [6, 8], 7, 33),
    ] {
        t.queued(2, 9);
        t.checking(10);
        t.opening(11);
        t.mapped(12);
        t.turn(13, 14);
        t.accepted(15);
        assert!(t.presented(2, 1, 16).is_none());
    }
    for bad in 0..10 {
        let mut t = Timing::compact(5, 6, 7, 8, 33);
        t.queued(2, if bad == 0 { 7 } else { 9 });
        if bad == 1 {
            t.queued(2, 9);
        }
        if bad != 2 {
            t.checking(if bad == 3 { 8 } else { 10 });
        }
        t.opening(if bad == 4 { 9 } else { 11 });
        t.mapped(if bad == 5 { 10 } else { 12 });
        t.turn(
            if bad == 6 { 11 } else { 13 },
            if bad == 7 { 12 } else { 14 },
        );
        t.turn(if bad == 8 { 13 } else { 14 }, 15);
        t.accepted(if bad == 9 { 14 } else { 16 });
        assert!(t.presented(2, 1, 17).is_none());
    }
}
