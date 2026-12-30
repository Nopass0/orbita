//! Real timer rotations around the first top-level configure.
use super::*;
use crate::context::Registers;

mod batch;
#[cfg(feature = "initial-paint")]
mod paint;
#[cfg(all(
    feature = "batch-turn",
    not(any(feature = "parallel-quantum", feature = "baseline-rotation",
        feature = "baseline-batch", feature = "extended-batch"))
))]
mod batch_turn;

fn launch(fs: &mut Store) -> (Machine<'_>, Local, Registers, u64) {
    let (mut m, stream, p) = connected(fs);
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.frame.metrics = Some(Box::default());
    let mut regs = Registers::default();
    let tid = m.thread(&regs, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    regs.rax = tid;
    (m, stream, regs, tid)
}

fn turns(m: &Machine<'_>) -> u16 {
    m.display
        .as_ref()
        .unwrap()
        .frame
        .metrics
        .as_ref()
        .unwrap()
        .leader_turns
}

#[cfg(feature = "baseline-rotation")]
#[test]
fn control_boot_uses_the_same_fifo_before_and_after_configure() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    for configured in [false, true] {
        if configured {
            begin(&mut m, &stream);
        }
        for expected in [tid, 1, tid, 1] {
            m.rotate(&mut r, true).unwrap();
            assert_eq!((m.tid, turns(&m)), (expected, 0));
        }
    }
}

#[cfg(not(feature = "baseline-rotation"))]
#[test]
fn only_a_connected_interactive_leader_gets_two_consecutive_turns() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    // open() has not yet been accepted by the display.
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax), (tid, 0));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 1);
    m.service_display();
    assert_eq!(turns(&m), 0);
    for n in 1..=4 {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax, turns(&m)), (1, tid, n));
        // Ordinary system calls cannot replenish a timer turn.
        m.rotate(&mut r, false).unwrap();
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax), (tid, 0));
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax), (1, tid));
    }
    begin(&mut m, &stream);
    m.rotate(&mut r, true).unwrap();
    #[cfg(feature = "initial-paint")]
    if super::super::paint::ENABLED {
        assert_eq!((m.tid, turns(&m)), (1, 5));
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (tid, 5));
        return;
    }
    assert_eq!((m.tid, turns(&m)), (tid, 4));
}

#[test]
fn a_second_connection_cannot_restart_the_display_budget() {
    let mut fs = Store::new();
    let (mut m, first, mut r, tid) = launch(&mut fs);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let second = connect(&mut m, p).unwrap();
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 2);
    begin(&mut m, &first);
    drop(first);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    // The configured client left without presenting any content. A live
    // connection still exists, but scheduling is already back to normal.
    for expected in [tid, 1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (expected, 0));
    }
    begin(&mut m, &second);
}

#[test]
fn voluntary_yields_signals_and_expired_slices_preempt_an_extra_turn() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    m.yield_thread();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, tid);
    m.rotate(&mut r, true).unwrap();
    m.tasks.notify(tid, 1 << 9);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, tid);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, 1);
    m.slice_deadline = Some(Instant::now());
    m.rotate(&mut r, true).unwrap();
    assert!(m.scheduler_parked);
    m.slice_deadline = None;
    m.poll_runnable(&mut r).unwrap();
    assert_eq!((m.tid, turns(&m)), (tid, 0));
}

#[cfg(not(feature = "baseline-rotation"))]
#[test]
fn never_extend_a_hidden_or_stalled_start_forever() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    m.display.as_mut().unwrap().interactive = false;
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, tid);
    m.rotate(&mut r, true).unwrap();
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.frame.metrics.as_mut().unwrap().leader_turns = 511;
    for selected in [1, tid, 1, tid, 1, tid] {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, selected);
    }
    assert_eq!(turns(&m), 512);
}

#[test]
fn a_futex_wake_or_pi_handoff_preempts_an_extra_turn() {
    for pi in [false, true] {
        let mut fs = Store::new();
        let (mut m, _stream, mut r, tid) = launch(&mut fs);
        m.service_display();
        let key = m.vm.allocate(4096, 4096, 3).unwrap();
        if pi {
            assert_eq!(m.futex([key, 6, 0, 0, 0, 0]), Ok(0));
        }
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, tid);
        let lock = if pi { 6 } else { 0 };
        assert_eq!(m.futex([key, lock, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, 1);
        if pi {
            assert_eq!(m.futex([key, 7, 0, 0, 0, 0]), Ok(0));
        } else {
            assert_eq!(m.futex([key, 1, 1, 0, 0, 0]), Ok(1));
        }
        // Both operations cleared wait before the timer fired.
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax, turns(&m)), (tid, 0, 0));
        if pi {
            assert_eq!(m.futex([key, 7, 0, 0, 0, 0]), Ok(0));
        }
        // A regular runnable peer can once more share a turn.
        m.rotate(&mut r, true).unwrap();
        m.rotate(&mut r, true).unwrap();
        let expected = if cfg!(feature = "baseline-rotation") { (tid, 0) } else { (1, 1) };
        assert_eq!((m.tid, turns(&m)), expected);
    }
}

#[test]
fn a_woken_waiter_is_selected_before_an_already_runnable_peer() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    m.yield_thread();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, tid);
    m.wait_signal(1 << 9, 0, None);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    // The following worker is runnable before poll. The signal wait that
    // precedes it becomes ready during poll, and must take priority.
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    m.tasks.notify(tid, 1 << 9);
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax, turns(&m)), (tid, 10, 0));
}

#[cfg(all(
    feature = "repeat-profile",
    not(any(feature = "parallel-quantum", feature = "baseline-rotation",
        feature = "baseline-batch", feature = "extended-batch", feature = "batch-turn"))
))]
mod repeat;

#[cfg(all(
    feature = "worker-budget",
    not(any(feature = "parallel-quantum", feature = "baseline-rotation",
        feature = "baseline-batch", feature = "extended-batch",
        feature = "batch-turn", feature = "repeat-profile"))
))]
mod budget;
