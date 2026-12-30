//! Stopped native queue with no launch profiler or synthetic scheduler ticks.
use super::*;
use crate::kernel::{LocalCalls, LocalReplies};

fn counts(m: &Machine<'_>) -> (u16, u16) {
    let s = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    (s.batch_handoffs, s.short_handoffs)
}

fn start_worker(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    m.clock_origin = Some(0);
    m.service_display();
    m.yield_thread();
    m.rotate(r, false).unwrap();
    assert_eq!(m.tid, tid);
}

fn resume_worker(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    // One ordinary extension, then normal FIFO selection.
    for expected in [1, tid] {
        m.rotate(r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
}

fn dispatch(m: &mut Machine<'_>, r: &mut Registers, number: u64) {
    r.rip += 2;
    r.rax = number;
    r.rax = m.dispatch(r, [0; 6]).unwrap().unwrap();
    assert_eq!(r.rax, if number == 39 { 1 } else { m.tid });
}

fn full(m: &mut Machine<'_>, r: &mut Registers, alternating: bool) {
    let mut calls = LocalCalls::new(m.linux_labels().unwrap());
    for i in 0..64 {
        let pid = alternating && i % 2 == 0;
        assert_eq!(
            calls.reply(
                if pid { 39 } else { 186 },
                [0; 3],
                || unreachable!(),
                |_, _| unreachable!()
            ),
            Some(if pid { 1 } else { m.tid })
        );
        r.rip += 2;
    }
    let n = if alternating { 39 } else { 186 };
    assert_eq!(
        calls.reply(n, [0; 3], || unreachable!(), |_, _| unreachable!()),
        None
    );
    dispatch(m, r, n);
    m.after_entry(r, calls.snapshot(), n, true, None).unwrap();
}

#[test]
fn last_full_batch_can_yield_once_more_without_changing_the_leader_limit() {
    let mut fs = Store::new();
    let (mut m, first, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    for i in 1..=128 {
        // Single-number repetition keeps the old one-return limit even
        // with the optional alternating series enabled.
        full(&mut m, &mut r, !cfg!(feature = "worker-series") && i % 2 == 0);
        assert_eq!((m.tid, counts(&m)), (1, (i, i - 1)));
        resume_worker(&mut m, &mut r, tid);
        let offer = m.take_repeat(m.linux_labels().is_some()).unwrap();
        assert_eq!(m.take_repeat(true), None);
        dispatch(&mut m, &mut r, 186);
        let pc = r.rip;
        m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(offer))
            .unwrap();
        assert_eq!((m.tid, counts(&m)), (1, (i, i)));
        resume_worker(&mut m, &mut r, tid);
        assert_eq!((r.rip, r.rax, turns(&m)), (pc, tid, 2 * i));
        assert_eq!(m.take_repeat(true), None);
    }
    // Neither a reconnect nor a later full batch reopens either limit.
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let _second = connect(&mut m, p).unwrap();
    drop(first);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    full(&mut m, &mut r, true);
    assert_eq!((m.tid, counts(&m), turns(&m)), (tid, (128, 128), 256));
    // A non-alternating pair cannot leave a usable short offer. The
    // series control has a higher global cap, covered in series.rs.
    assert_eq!(m.take_repeat(true), None);
    #[cfg(not(feature = "worker-series"))]
    assert!(!m.display.as_ref().unwrap().allow_batch_handoff(true));
    for _ in 256..512 {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, 1);
        resume_worker(&mut m, &mut r, tid);
    }
    for expected in [1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
    assert_eq!(turns(&m), 512);
}

#[cfg(feature = "worker-series")]
mod series;

#[test]
fn interrupted_or_nonmatching_stops_dont_buy_more_full_batches() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    for i in 1..=128 {
        full(&mut m, &mut r, false);
        resume_worker(&mut m, &mut r, tid);
        let offer = m.take_repeat(true).unwrap();
        match i % 3 {
            0 => {
                // Entry interrupted before dispatch. No carry to the next entry.
                m.rotate(&mut r, true).unwrap();
                resume_worker(&mut m, &mut r, tid);
            }
            1 => {
                dispatch(&mut m, &mut r, 39);
                m.after_entry(&mut r, LocalReplies::default(), 39, true, Some(offer))
                    .unwrap();
            }
            _ => m
                .after_entry(&mut r, LocalReplies::default(), 186, false, Some(offer))
                .unwrap(),
        }
        assert_eq!(
            (m.tid, counts(&m), m.take_repeat(true)),
            (tid, (i, 0), None)
        );
    }
    full(&mut m, &mut r, true);
    assert_eq!(
        (m.tid, counts(&m), m.take_repeat(true)),
        (tid, (128, 0), None)
    );
}

#[test]
fn revoked_before_entry_or_after_dispatch_is_not_a_short_handoff() {
    for case in 0..10 {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        start_worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, false);
        if case == 0 {
            m.tasks.notify(tid, 1 << 9);
            m.rotate(&mut r, true).unwrap();
        } else {
            resume_worker(&mut m, &mut r, tid);
        }
        match case {
            0 => assert_ne!(m.local.ready_signals(), 0),
            1 => m.tasks.notify(1, 1 << 9),
            2 => m.trace = true,
            3 => m.slice_deadline = Some(Instant::now()),
            4 => begin(&mut m, &stream),
            _ => {
                let offer = m.take_repeat(true).unwrap();
                dispatch(&mut m, &mut r, 186);
                match case {
                    5 => m.tasks.notify(1, 1 << 9),
                    6 => assert!(m.local.queue(1 << 9)),
                    7 => m.slice_deadline = Some(Instant::now()),
                    8 => begin(&mut m, &stream),
                    _ => m.display.as_mut().unwrap().interactive = false,
                }
                m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(offer))
                    .unwrap();
                assert_eq!(r.rax, tid);
            }
        }
        assert_eq!(
            m.take_repeat(m.linux_labels().is_some()),
            None,
            "case {case}"
        );
        assert_eq!(
            (m.tid, counts(&m), m.take_repeat(true)),
            (tid, (1, 0), None)
        );
    }
}

#[test]
fn a_short_return_also_gives_an_earlier_peer_priority() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    start_worker(&mut m, &mut r, tid);
    full(&mut m, &mut r, true);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let third = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    resume_worker(&mut m, &mut r, tid);
    let offer = m.take_repeat(true).unwrap();
    dispatch(&mut m, &mut r, 186);
    m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(offer))
        .unwrap();
    assert_eq!(
        (m.tid, counts(&m), m.take_repeat(true)),
        (third, (1, 1), None)
    );
}

#[test]
fn blocked_leader_and_a_ready_io_retry_cannot_carry_a_short_return() {
    for blocked in [false, true] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
        let pipe = m.vm.word(p).unwrap();
        let reader = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        let args = [pipe & u64::from(u32::MAX), p + 16, 1, 0, 0, 0];
        start_worker(&mut m, &mut r, tid);
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, reader);
        assert_eq!(m.files(0, args), Err(11));
        assert!(m.defer_local_io(0, args));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, 1);
        start_worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, false);
        assert_eq!(m.tid, 1);
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, 1);
        if blocked {
            assert_eq!(m.futex([p + 64, 0, 0, 0, 0, 0]), Ok(0));
            m.rotate(&mut r, false).unwrap();
        } else {
            assert_eq!(m.events.write((pipe >> 32) as i32, b"x", 1), Ok(1));
            m.rotate(&mut r, true).unwrap();
            assert_eq!(m.tid, reader);
            assert!(m.tasks.take_io_retry());
            assert_eq!(m.files(0, args), Ok(1));
            assert_eq!(m.files(0, args), Err(11));
            m.yield_thread();
            m.rotate(&mut r, false).unwrap();
        }
        assert_eq!(
            (m.tid, counts(&m), m.take_repeat(true)),
            (tid, (1, 0), None)
        );
    }
}
