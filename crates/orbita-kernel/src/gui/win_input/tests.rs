use super::Probe;

fn visible(id: u64) -> bool {
    id == 17
}

fn approve(p: &Probe) {
    p.frame(3., Some((1., 2.)));
    p.approve(17, 40, 4.);
}

fn running(p: &Probe) {
    approve(p);
    p.finish(visible);
    p.frame(5., None);
    p.poll(17, 40);
}

fn ready(p: &Probe) {
    running(p);
    p.complete(6., 7., true);
}

fn result(p: &Probe) {
    ready(p);
    p.drawn(17, 41, 8.);
    p.finish(visible);
}

fn no_result(p: &Probe) {
    p.finish(visible);
    assert!(p.presented(5., 9., visible).is_none());
    p.frame(10., None);
    p.poll(17, 40);
    p.complete(11., 12., true);
    p.drawn(17, 41, 13.);
    p.finish(visible);
    assert!(p.presented(10., 14., visible).is_none());
}

#[test]
fn exact_stamp_after_an_older_raster_job_is_reported_only_once() {
    let p = Probe::default();
    result(&p);
    assert!(p.presented(3., 8., visible).is_none());
    let record = p.presented(5., 9., visible).unwrap();
    assert_eq!(
        record.to_string(),
        "win-input: window=17 sequence=40 poll_us=1000000 release_us=2000000 approval_frame_us=3000000 approved_us=4000000 frame_us=5000000 begin_us=6000000 ready_us=7000000 drawn_us=8000000 submitted_us=9000000"
    );
    assert!(p.presented(5., 10., visible).is_none());
}

#[test]
fn no_later_animation_or_coalesced_frame_can_substitute_for_the_result() {
    for frame in [5.0000001, 6., f64::NAN, f64::INFINITY] {
        let p = Probe::default();
        result(&p);
        assert!(p.presented(frame, 9., visible).is_none());
        no_result(&p);
    }
}

#[test]
fn missing_or_unordered_input_cannot_start_a_measurement() {
    for edge in [
        None,
        Some((0., 2.)),
        Some((2., 1.)),
        Some((1., 4.)),
        Some((1., f64::NAN)),
    ] {
        let p = Probe::default();
        p.frame(3., edge);
        p.approve(17, 40, 4.);
        p.finish(visible);
        p.frame(5., None);
        p.poll(17, 40);
        p.complete(6., 7., true);
        p.drawn(17, 41, 8.);
        no_result(&p);
    }
}

#[test]
fn closing_or_hiding_the_window_at_any_stage_discards_the_sample() {
    for step in 0..4 {
        let p = Probe::default();
        approve(&p);
        p.finish(|_| step != 0);
        p.frame(5., None);
        p.poll(17, 40);
        p.complete(6., 7., true);
        p.drawn(17, 41, 8.);
        p.finish(|_| step != 1);
        if step == 2 {
            p.frame(6., None);
            p.finish(|_| false);
        }
        assert!(p.presented(5., 9., |_| step != 3).is_none());
        no_result(&p);
    }
}

#[test]
fn wrong_owner_or_replaced_page_never_completes_an_earlier_click() {
    for (wid, seq, out, done) in [
        (99, 40, 17, 41),
        (17, 41, 17, 41),
        (17, 40, 99, 41),
        (17, 40, 17, 42),
    ] {
        let p = Probe::default();
        approve(&p);
        p.finish(visible);
        p.frame(5., None);
        p.poll(wid, seq);
        p.complete(6., 7., true);
        p.drawn(out, done, 8.);
        no_result(&p);
    }
}

#[test]
fn failed_command_skipped_draw_and_skipped_poll_do_not_survive_the_frame() {
    for step in 0..4 {
        let p = Probe::default();
        approve(&p);
        p.finish(visible);
        p.frame(5., None);
        if step != 0 {
            p.poll(17, 40);
        }
        if step != 1 {
            p.complete(6., 7., step != 2);
        }
        if step != 3 {
            p.drawn(17, 41, 8.);
        }
        no_result(&p);
    }
}

#[test]
fn execution_and_presentation_must_be_monotonic() {
    for (begin, ready, drawn, end) in [
        (4., 7., 8., 9.),
        (6., 5., 8., 9.),
        (6., 7., 6., 9.),
        (6., 7., 8., 7.),
        (6., f64::NAN, 8., 9.),
        (6., 7., f64::INFINITY, 9.),
        (6., 7., 8., f64::NAN),
    ] {
        let p = Probe::default();
        running(&p);
        p.complete(begin, ready, true);
        p.drawn(17, 41, drawn);
        p.finish(visible);
        assert!(p.presented(5., end, visible).is_none());
        no_result(&p);
    }
}

#[test]
fn a_new_request_cancels_a_result_waiting_for_submission() {
    let p = Probe::default();
    result(&p);
    p.frame(11., Some((9., 10.)));
    p.approve(17, 44, 12.);
    p.finish(visible);
    assert!(p.presented(5., 13., visible).is_none());
    p.frame(14., None);
    p.poll(17, 44);
    p.complete(15., 16., true);
    p.drawn(17, 45, 17.);
    p.finish(visible);
    assert!(p.presented(14., 18., visible).is_some());
}

#[test]
fn only_a_confirmed_visible_launch_requests_one_immediate_layout() {
    let p = Probe::default();
    assert!(!p.finish(visible));
    p.frame(1., None);
    p.approve(17, 40, 2.);
    assert!(!p.finish(visible));
    approve(&p);
    assert!(p.finish(visible));
    assert!(!p.finish(visible));
    p.frame(5., None);
    p.poll(17, 40);
    p.complete(6., 27., true);
    p.drawn(17, 41, 28.);
    assert!(!p.finish(visible));
    assert!(p.presented(3., 29., visible).is_none());
    assert!(p.presented(5., 30., visible).is_some());
    assert!(!p.finish(visible));
}

#[test]
fn a_cancelled_click_or_an_intervening_release_cannot_rearm_the_request() {
    for step in 0..3 {
        let p = Probe::default();
        approve(&p);
        assert_eq!(p.finish(|_| step != 0), step != 0);
        if step == 1 {
            assert!(!p.finish(|_| false));
        }
        p.frame(6., (step == 2).then_some((5., 6.)));
        p.poll(17, 40);
        p.complete(7., 8., true);
        p.drawn(17, 41, 9.);
        assert!(!p.finish(visible));
        assert!(p.presented(6., 10., visible).is_none());
    }
}

#[test]
fn the_next_layout_requires_a_committed_approval_and_matching_poll() {
    for commit in [false, true] {
        let p = Probe::default();
        approve(&p);
        if commit {
            assert!(p.finish(visible));
        }
        p.frame(5., None);
        if !commit {
            p.poll(17, 40);
        }
        assert!(!p.finish(visible));
        no_result(&p);
    }
}
