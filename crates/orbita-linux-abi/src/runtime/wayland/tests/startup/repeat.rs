//! Full local batches and genuine dispatch stops on the stopped thread queue.
use super::*;
use crate::kernel::{LocalCalls, LocalReplies};

fn worker(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    m.clock_origin = Some(0);
    m.launch.begin(|| 0);
    m.service_display();
    m.yield_thread();
    m.rotate(r, false).unwrap();
    assert_eq!(m.tid, tid);
}

fn full(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    let mut calls = LocalCalls::new(m.linux_labels().unwrap());
    for _ in 0..64 {
        assert_eq!(
            calls.reply(186, [0; 3], || unreachable!(), |_, _| unreachable!()),
            Some(tid)
        );
        r.rip += 2;
    }
    assert_eq!(
        calls.reply(186, [0; 3], || unreachable!(), |_, _| unreachable!()),
        None
    );
    r.rip += 2;
    r.rax = 186;
    r.rax = m.dispatch(r, [0; 6]).unwrap().unwrap();
    assert_eq!(r.rax, tid);
    m.after_entry(r, calls.snapshot(), 186, true, None).unwrap();
    assert_eq!(m.tid, 1);
}

fn resume_worker(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    for expected in [1, tid] {
        m.rotate(r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
}

#[test]
fn full_batch_buys_at_most_one_real_trap_and_the_budget_never_grows() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    worker(&mut m, &mut r, tid);
    for i in 1..=64 {
        full(&mut m, &mut r, tid);
        resume_worker(&mut m, &mut r, tid);
        let offer = m.take_repeat(m.linux_labels().is_some());
        assert_eq!(
            offer.map(|key| (key.worker, key.number, key.tail)),
            REPEAT_HANDOFF.then_some((tid, 186, [186; 2]))
        );
        assert_eq!(m.take_repeat(true), None);
        if let Some(key) = offer {
            r.rip += 2;
            let pc = r.rip;
            r.rax = 186;
            r.rax = m.dispatch(&mut r, [0; 6]).unwrap().unwrap();
            m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(key)).unwrap();
            assert_eq!(m.tid, 1);
            resume_worker(&mut m, &mut r, tid);
            assert_eq!((r.rip, r.rax), (pc, tid));
            assert_eq!(m.take_repeat(true), None);
        } else {
            full(&mut m, &mut r, tid);
            resume_worker(&mut m, &mut r, tid);
            assert_eq!(m.take_repeat(true), None);
        }
        let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
        assert_eq!((stats.batch_handoffs, turns(&m)), (2 * i, 2 * i));
    }
    m.after_syscall(&mut r, 64, 186, true).unwrap();
    assert_eq!(m.tid, tid);
    let counters = m.launch.finish().unwrap().repeat;
    assert_eq!(
        counters,
        if REPEAT_HANDOFF {
            [64; 5]
        } else {
            [127, 0, 0, 0, 0]
        }
    );
}

#[test]
fn no_offer_for_signals_waits_yields_filtered_or_incomplete_entries() {
    for case in 0..10 {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, tid);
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
                let key = m.vm.allocate(4096, 4096, 3).unwrap();
                assert_eq!(m.futex([key, 0, 0, 0, 0, 0]), Ok(0));
            }
            _ => {}
        }
        m.rotate(&mut r, case != 5).unwrap();
        assert_eq!(m.tid, tid);
        match case {
            6 => m.trace = true,
            7 => m.expires = Some(Instant::now()),
            8 => m.slice_deadline = Some(Instant::now()),
            9 => m.tasks.notify(1, 1 << 9),
            _ => {}
        }
        assert_eq!(
            m.take_repeat(m.linux_labels().is_some()),
            None,
            "case {case}"
        );
        assert_eq!(m.take_repeat(true), None);
        assert_eq!(m.launch.finish().unwrap().repeat, [0; 5]);
    }
}

#[cfg(feature = "repeat-handoff")]
#[test]
fn timer_error_or_different_call_cannot_transfer_or_rearm() {
    for case in 0..5 {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, tid);
        resume_worker(&mut m, &mut r, tid);
        let offer = m.take_repeat(true).unwrap();
        if case == 0 {
            m.launch.repeat_stop(Some(crate::kernel::Stop::Timer));
            m.rotate(&mut r, true).unwrap();
            resume_worker(&mut m, &mut r, tid);
        } else {
            let (completed, number, ok) = match case {
                1 => (0, 186, false),
                2 => (0, 39, true),
                3 => (0, 1, true),
                _ => (1, 186, true),
            };
            m.after_entry(&mut r, LocalReplies::count_only(completed), number, ok, Some(offer))
                .unwrap();
        }
        assert_eq!(m.tid, tid);
        assert_eq!(m.take_repeat(true), None);
        let stats = m.launch.finish().unwrap();
        assert_eq!(stats.repeat, [1, 1, 0, 0, 0]);
        assert_eq!(stats.repeat_misses[[0, 4, 8, 6, 3][case]], 1);
        assert_eq!(stats.repeat_misses.iter().sum::<u16>(), 1);
    }
}

#[cfg(feature = "repeat-handoff")]
#[test]
fn any_earlier_peer_runs_before_the_main_thread() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    worker(&mut m, &mut r, tid);
    full(&mut m, &mut r, tid);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let third = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    resume_worker(&mut m, &mut r, tid);
    let offer = m.take_repeat(true).unwrap();
    m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(offer)).unwrap();
    assert_eq!(m.tid, third);
    assert_eq!(m.take_repeat(true), None);
    assert_eq!(m.launch.finish().unwrap().repeat, [1, 1, 1, 1, 0]);
}

#[cfg(feature = "repeat-handoff")]
#[test]
fn alternating_pairs_yield_only_with_the_exact_batch_suffix_and_preserve_the_result() {
    for (suffix, abab) in [([39, 186], 1), ([186, 39], 0), ([39, 39], 0)] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        worker(&mut m, &mut r, tid);
        let mut calls = LocalCalls::new(m.linux_labels().unwrap());
        for n in (0..62).map(|_| 104).chain(suffix) {
            assert!(calls.reply(n, [0; 3], || 0, |_, _| false).is_some());
            r.rip += 2;
        }
        r.rip += 2;
        r.rax = 39;
        r.rax = m.dispatch(&mut r, [0; 6]).unwrap().unwrap();
        assert_eq!(r.rax, 1);
        m.after_entry(&mut r, calls.snapshot(), 39, true, None).unwrap();
        assert_eq!(m.tid, 1);
        resume_worker(&mut m, &mut r, tid);
        let offer = m.take_repeat(true).unwrap();
        r.rip += 2;
        r.rax = 186;
        r.rax = m.dispatch(&mut r, [0; 6]).unwrap().unwrap();
        let pc = r.rip;
        m.after_entry(&mut r, LocalReplies::default(), 186, true, Some(offer)).unwrap();
        if abab == 1 {
            // The leader has been selected. Its turn is only charged
            // after it has actually run, on the next timer.
            assert_eq!((m.tid, turns(&m)), (1, 1));
            resume_worker(&mut m, &mut r, tid);
            let frame = &m.display.as_ref().unwrap().frame;
            assert_eq!((frame.metrics.as_ref().unwrap().batch_handoffs, turns(&m)), (2, 2));
        }
        assert_eq!((m.tid, r.rax, r.rip), (tid, tid, pc));
        assert_eq!(m.take_repeat(true), None);
        let stats = m.launch.finish().unwrap();
        assert_eq!(stats.repeat, [1, 1, abab, abab, abab]);
        assert_eq!(stats.repeat_pairs, abab);
        assert_eq!(stats.repeat_misses[7], 1 - abab);
        assert_eq!(stats.repeat_misses.iter().sum::<u16>(), 1 - abab);
    }
}

#[cfg(feature = "repeat-handoff")]
#[test]
fn an_issued_entry_has_one_reason_and_unsuccessful_calls_never_match_the_pair() {
    for (slot, n, ok, count) in [
        (3, 39, true, 1), (4, 39, false, 0), (6, 1, true, 0), (8, 39, true, 0),
        (11, 228, true, 0), (14, 104, true, 0),
    ] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, tid);
        resume_worker(&mut m, &mut r, tid);
        let mut key = m.take_repeat(true).unwrap();
        m.launch.repeat_stop(Some(crate::kernel::Stop::Syscall));
        key.tail = if slot == 8 { [186, 186] } else { [186, 39] };
        m.after_entry(&mut r, LocalReplies::count_only(count), n, ok, Some(key)).unwrap();
        assert_eq!(m.tid, tid);
        let stats = m.launch.finish().unwrap();
        assert_eq!(stats.repeat_misses[slot], 1);
        assert_eq!(stats.repeat_misses.iter().sum::<u16>(), 1);
        assert_eq!(stats.repeat_pairs, 0);
    }
}

#[cfg(feature = "repeat-handoff")]
#[test]
fn interrupted_worker_cannot_supply_a_pair_for_the_next_entry() {
    use crate::kernel::Stop;
    for stop in [Some(Stop::UserFault), Some(Stop::Breakpoint), None] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        worker(&mut m, &mut r, tid);
        full(&mut m, &mut r, tid);
        resume_worker(&mut m, &mut r, tid);
        assert!(m.take_repeat(true).is_some());
        m.launch.repeat_stop(stop);
        assert_eq!(m.take_repeat(true), None);
        let stats = m.launch.finish().unwrap();
        assert_eq!(stats.repeat, [1, 1, 0, 0, 0]);
        assert_eq!(stats.repeat_misses[1], 1);
        assert_eq!(stats.repeat_misses.iter().sum::<u16>(), 1);
    }
}
