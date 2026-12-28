//! Real timer rotations around the first top-level configure.
use super::*;
use crate::context::Registers;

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
    assert_eq!((m.tid, turns(&m)), (tid, 4));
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
