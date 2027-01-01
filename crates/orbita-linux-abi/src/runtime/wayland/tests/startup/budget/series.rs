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
fn alternating_worker_stays_within_the_same_display_budget() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    // One two-byte trap per completed request in this stopped-frame test.
    let before = r.rip;
    let (full_limit, short_limit, per_batch, calls) = if cfg!(feature = "worker-balance") {
        (64, 448, 7, 4608)
    } else {
        (128, 384, 3, 8704)
    };
    for full_count in 1..=full_limit {
        full(&mut m, &mut r, true);
        assert_eq!(m.tid, 1);
        resume_worker(&mut m, &mut r, tid);
        for index in 1..=per_batch {
            let number = if index % 2 == 1 { 186 } else { 39 };
            short(&mut m, &mut r, tid, number);
            assert_eq!(counts(&m), (full_count, per_batch * (full_count - 1) + index));
        }
        assert_eq!(m.take_repeat(true), None);
        assert_eq!(turns(&m), full_count * (per_batch + 1));
    }
    assert_eq!(r.rip - before, 2 * calls);
    assert_eq!(counts(&m), (full_limit, short_limit));
    assert!(!m.display.as_ref().unwrap().allow_batch_handoff(false));
    // A new connection grants neither fresh offers nor timer extensions.
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let _second = connect(&mut m, p).unwrap();
    drop(stream);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    full(&mut m, &mut r, true);
    assert_eq!((m.tid, counts(&m), turns(&m)), (tid, (full_limit, short_limit), 512));
    assert!(!m.display.as_ref().unwrap().allow_batch_handoff(true));
    for expected in [1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
}

#[test]
fn a_repeated_number_cannot_continue_an_alternating_pair() {
    let extra = if cfg!(feature = "worker-balance") { 6 } else { 2 };
    for matched in 1..=extra {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        start_worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, true);
        resume_worker(&mut m, &mut r, tid);
        for i in 1..=matched {
            short(&mut m, &mut r, tid, if i % 2 == 1 { 186 } else { 39 });
        }
        let offer = m.take_repeat(true).unwrap();
        let wrong = if matched % 2 == 1 { 186 } else { 39 };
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

#[cfg(feature = "worker-balance")]
#[test]
fn interrupted_and_complete_series_share_one_limit_even_in_the_middle_of_a_pair() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    // One single-number repetition, then 63 uninterrupted runs.
    full(&mut m, &mut r, false);
    resume_worker(&mut m, &mut r, tid);
    short(&mut m, &mut r, tid, 186);
    assert_eq!(m.take_repeat(true), None);
    for _ in 0..63 {
        full(&mut m, &mut r, true);
        resume_worker(&mut m, &mut r, tid);
        for number in [186, 39, 186, 39, 186, 39, 186] {
            short(&mut m, &mut r, tid, number);
        }
        assert_eq!(m.take_repeat(true), None);
    }
    assert_eq!(counts(&m), (64, 442));
    // Only six handoffs remain. The next two offers must be lost.
    full(&mut m, &mut r, true);
    resume_worker(&mut m, &mut r, tid);
    for number in [186, 39, 186, 39, 186] {
        short(&mut m, &mut r, tid, number);
    }
    assert_eq!((counts(&m), turns(&m)), ((65, 447), 512));
    assert_eq!(m.take_repeat(true), None);
    full(&mut m, &mut r, true);
    assert_eq!((m.tid, counts(&m)), (tid, (65, 447)));
}

#[cfg(feature = "worker-balance")]
#[test]
fn a_queued_signal_cancels_even_the_last_continuation() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    full(&mut m, &mut r, true);
    resume_worker(&mut m, &mut r, tid);
    for number in [186, 39, 186, 39, 186, 39] {
        short(&mut m, &mut r, tid, number);
    }
    m.tasks.notify(1, 1 << 9);
    assert_eq!(m.take_repeat(true), None);
    assert_eq!((m.tid, counts(&m)), (tid, (1, 6)));
}
