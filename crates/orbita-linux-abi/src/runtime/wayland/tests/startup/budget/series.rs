//! Exercise completed ordinary dispatches only. Every handoff must run
//! through the normal queue, leave the worker's reply intact and expire.
use super::*;

fn short(m: &mut Machine<'_>, r: &mut Registers, tid: u64, number: u64) {
    let offer = m.take_repeat(m.linux_labels().is_some()).unwrap();
    assert_eq!(m.take_repeat(true), None);
    dispatch(m, r, number);
    let saved = (r.rip, r.rax);
    m.after_entry(r, LocalReplies::default(), number, true, Some(offer))
        .unwrap();
    assert_eq!(m.tid, 1);
    resume_worker(m, r, tid);
    assert_eq!((r.rip, r.rax), saved);
}

#[test]
fn alternating_worker_reaches_both_limits_without_creating_a_fifth_turn() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    for full_count in 1..=128 {
        full(&mut m, &mut r, true);
        assert_eq!(m.tid, 1);
        resume_worker(&mut m, &mut r, tid);
        for (index, number) in [(1, 186), (2, 39), (3, 186)] {
            short(&mut m, &mut r, tid, number);
            assert_eq!(counts(&m), (full_count, 3 * (full_count - 1) + index));
        }
        assert_eq!(m.take_repeat(true), None);
        assert_eq!(turns(&m), full_count * 4);
    }
    // A new connection grants neither fresh offers nor timer extensions.
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let _second = connect(&mut m, p).unwrap();
    drop(stream);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    full(&mut m, &mut r, true);
    assert_eq!((m.tid, counts(&m), turns(&m)), (tid, (128, 384), 512));
    assert!(!m.display.as_ref().unwrap().allow_batch_handoff(true));
    for expected in [1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
}

#[test]
fn a_repeated_number_cannot_continue_an_alternating_pair() {
    for matched in 1..=2 {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        start_worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, true);
        resume_worker(&mut m, &mut r, tid);
        short(&mut m, &mut r, tid, 186);
        if matched == 2 {
            short(&mut m, &mut r, tid, 39);
        }
        let offer = m.take_repeat(true).unwrap();
        let wrong = if matched == 1 { 186 } else { 39 };
        dispatch(&mut m, &mut r, wrong);
        m.after_entry(&mut r, LocalReplies::default(), wrong, true, Some(offer))
            .unwrap();
        assert_eq!(
            (m.tid, counts(&m), m.take_repeat(true)),
            (tid, (1, matched), None)
        );
    }
}

#[test]
fn continuation_expires_on_signals_deadlines_configuration_or_an_unsuccessful_call() {
    for case in 0..8 {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        start_worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, true);
        resume_worker(&mut m, &mut r, tid);
        short(&mut m, &mut r, tid, 186);
        match case {
            0 => m.tasks.notify(1, 1 << 9),
            1 => m.trace = true,
            2 => m.slice_deadline = Some(Instant::now()),
            3 => begin(&mut m, &stream),
            _ => {
                let offer = m.take_repeat(true).unwrap();
                dispatch(&mut m, &mut r, 39);
                match case {
                    4 => assert!(m.local.queue(1 << 9)),
                    5 => begin(&mut m, &stream),
                    6 => m.tasks.notify(1, 1 << 9),
                    _ => {}
                }
                m.after_entry(&mut r, LocalReplies::default(), 39, case != 7, Some(offer))
                    .unwrap();
            }
        }
        assert_eq!(
            m.take_repeat(m.linux_labels().is_some()),
            None,
            "case {case}"
        );
        assert_eq!((counts(&m), m.tid), ((1, 1), tid), "case {case}");
    }
}

#[test]
fn continued_handoff_respects_an_earlier_peer_and_discards_the_remainder() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    full(&mut m, &mut r, true);
    resume_worker(&mut m, &mut r, tid);
    let first = m.take_repeat(true).unwrap();
    dispatch(&mut m, &mut r, 186);
    m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(first))
        .unwrap();
    assert_eq!(m.tid, 1);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let third = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    resume_worker(&mut m, &mut r, tid);
    let renewed = m.take_repeat(true).unwrap();
    dispatch(&mut m, &mut r, 39);
    m.after_entry(&mut r, LocalReplies::default(), 39, true, Some(renewed))
        .unwrap();
    assert_eq!((m.tid, counts(&m)), (third, (1, 2)));
    m.yield_thread();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    resume_worker(&mut m, &mut r, tid);
    assert_eq!(m.take_repeat(true), None);
}
