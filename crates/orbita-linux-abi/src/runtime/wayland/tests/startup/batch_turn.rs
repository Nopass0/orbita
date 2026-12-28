//! The extra decision follows a completed batch. Timers still enter poll,
//! and neither the reply limit nor the per-display budgets may change.
use super::*;
use crate::kernel::LocalCalls;

fn counts(m: &Machine<'_>) -> (u16, u16, u16) {
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    (stats.batch_handoffs, stats.leader_turns, stats.batch_turns)
}

fn yield_now(m: &mut Machine<'_>, r: &mut Registers) {
    m.yield_thread();
    m.rotate(r, false).unwrap();
}

fn handoff(m: &mut Machine<'_>, r: &mut Registers) {
    m.service_display();
    yield_now(m, r);
    assert_ne!(m.tid, 1);
    m.after_syscall(r, 64, 39, true).unwrap();
    assert_eq!((m.tid, counts(m)), (1, (1, 0, 0)));
}

#[test]
fn fixed_series_keeps_64_replies_one_stop_and_all_worker_registers() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.clock_origin = Some(0);
    m.service_display();
    yield_now(&mut m, &mut r);
    for batch in 1..=128 {
        assert_eq!(m.tid, tid);
        let mut calls = LocalCalls::new(m.linux_labels().unwrap());
        for count in 0..=64 {
            let n = if count % 2 == 0 { 186 } else { 39 };
            let expected = if n == 186 { tid } else { 1 };
            r.rip += 2;
            let reply = calls.reply(n, [0; 3], || unreachable!(), |_, _| unreachable!());
            if count != 64 {
                assert_eq!(reply, Some(expected));
                continue;
            }
            assert_eq!((reply, calls.completed()), (None, 64));
            r.rax = n;
            r.rax = m.dispatch(&mut r, [0; 6]).unwrap().unwrap();
            assert_eq!(r.rax, expected);
            m.after_syscall(&mut r, calls.completed(), n, true).unwrap();
        }
        assert_eq!(m.tid, 1);
        for expected in [1, 1, tid] {
            m.rotate(&mut r, true).unwrap();
            assert_eq!(m.tid, expected);
        }
        assert_eq!(counts(&m), (batch, 2 * batch, batch));
        assert_eq!((r.rax, r.rip), (tid, u64::from(batch) * 130));
    }
    // A stop after the 128th handoff does not arm another extension.
    m.after_syscall(&mut r, 64, 186, true).unwrap();
    assert_eq!(m.tid, tid);
    for expected in [1, 1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
    assert_eq!(counts(&m), (128, 257, 128));
}

#[test]
fn yields_configuration_signals_and_slice_boundaries_cancel_the_offer() {
    for case in 0..7 {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        handoff(&mut m, &mut r);
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, 1);
        match case {
            0 => m.yield_thread(),
            1 => begin(&mut m, &stream),
            2 => m.tasks.notify(tid, 1 << 9),
            3 => m.display.as_mut().unwrap().interactive = false,
            4 => {
                m.slice_deadline = Some(Instant::now());
                assert_eq!(m.resume(&mut r).unwrap(), None);
                m.slice_deadline = None;
            }
            5 => {
                m.slice_deadline = Some(Instant::now());
                m.rotate(&mut r, true).unwrap();
                assert!(m.scheduler_parked);
                m.slice_deadline = None;
            }
            _ => {
                let key = m.vm.allocate(4096, 4096, 3).unwrap();
                assert_eq!(m.futex([key, 0, 0, 0, 0, 0]), Ok(0));
            }
        }
        if m.scheduler_parked {
            m.poll_runnable(&mut r).unwrap();
        } else {
            m.rotate(&mut r, case != 6).unwrap();
        }
        assert_eq!((m.tid, counts(&m)), (tid, (1, 1, 0)), "case {case}");
    }
}

#[test]
fn the_second_extension_spends_the_existing_turn_budget() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    handoff(&mut m, &mut r);
    m.display.as_mut().unwrap().frame.metrics.as_mut().unwrap().leader_turns = 511;
    for expected in [1, tid, 1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
    assert_eq!(counts(&m), (1, 512, 0));
}

#[test]
fn a_new_peer_prevents_the_third_interval_and_keeps_fifo_order() {
    for before_first in [true, false] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        handoff(&mut m, &mut r);
        if !before_first {
            m.rotate(&mut r, true).unwrap();
        }
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let third = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        if before_first {
            m.rotate(&mut r, true).unwrap();
        }
        assert_eq!(m.tid, 1);
        for expected in [tid, third, 1] {
            m.rotate(&mut r, true).unwrap();
            assert_eq!(m.tid, expected);
        }
        assert_eq!(counts(&m), (1, 1, 0));
    }
}

#[test]
fn a_ready_io_retry_cancels_the_third_interval_without_consuming_data() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap();
    let reader = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    yield_now(&mut m, &mut r);
    yield_now(&mut m, &mut r);
    assert_eq!(m.tid, reader);
    let args = [pipe & u64::from(u32::MAX), p + 16, 1, 0, 0, 0];
    assert_eq!(m.files(0, args), Err(11));
    assert!(m.defer_local_io(0, args));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    handoff(&mut m, &mut r);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 1);
    assert_eq!(m.events.write((pipe >> 32) as i32, b"x", 1), Ok(1));
    m.rotate(&mut r, true).unwrap();
    // The older blocked reader is now first in the queue.
    assert_eq!((m.tid, counts(&m)), (reader, (1, 1, 0)));
    assert!(m.tasks.take_io_retry());
    assert_eq!(m.files(0, args), Ok(1));
    assert_eq!(m.files(0, args), Err(11));
    yield_now(&mut m, &mut r);
    assert_eq!(m.tid, tid);
}
