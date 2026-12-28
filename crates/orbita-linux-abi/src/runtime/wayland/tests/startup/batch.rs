//! Check real runnable queues and the independent worker budget.
use super::*;

fn batches(m: &Machine<'_>) -> u16 {
    m.display
        .as_ref()
        .unwrap()
        .frame
        .metrics
        .as_deref()
        .unwrap()
        .batch_handoffs
}

fn yield_now(m: &mut Machine<'_>, r: &mut Registers) {
    m.yield_thread();
    m.rotate(r, false).unwrap();
}

#[test]
fn only_a_successful_full_local_call_can_handoff_a_worker() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!(m.tid, 1);
    yield_now(&mut m, &mut r);
    assert_eq!(m.tid, tid);
    r.rax = tid;
    r.rip = 0x7110;
    for (count, n, ok) in [
        (0, 39, true),
        (63, 201, true),
        (65, 39, true),
        (64, 1, true),
        (64, 228, false),
    ] {
        m.after_syscall(&mut r, count, n, ok).unwrap();
        assert_eq!((m.tid, batches(&m)), (tid, 0));
    }
    m.after_syscall(&mut r, 64, 186, true).unwrap();
    if cfg!(any(
        feature = "baseline-batch",
        feature = "baseline-rotation"
    )) {
        assert_eq!((m.tid, batches(&m)), (tid, 0));
    } else {
        assert_eq!((m.tid, batches(&m), turns(&m)), (1, 1, 0));
        yield_now(&mut m, &mut r);
    }
    assert_eq!((m.tid, r.rax, r.rip), (tid, tid, 0x7110));
}

#[test]
fn no_handoff_while_the_leader_sleeps_or_when_yielding_explicitly() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    let key = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(m.futex([key, 0, 0, 0, 0, 0]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m)), (tid, 0));
    assert_eq!(m.futex([key, 1, 1, 0, 0, 0]), Ok(1));
    m.yield_thread();
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m)), (1, 0));
}

#[test]
fn no_handoff_for_unaccepted_noninteractive_or_configured_displays() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    yield_now(&mut m, &mut r);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!(m.tid, tid);
    m.service_display();
    m.display.as_mut().unwrap().interactive = false;
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!(m.tid, tid);
    m.display.as_mut().unwrap().interactive = true;
    m.slice_deadline = Some(Instant::now());
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!(m.tid, tid);
    m.slice_deadline = None;
    begin(&mut m, &stream);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m)), (tid, 0));
}

#[cfg(not(any(feature = "baseline-batch", feature = "baseline-rotation")))]
#[test]
fn a_batch_never_skips_an_earlier_peer_to_run_the_leader() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let third = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    yield_now(&mut m, &mut r);
    assert_eq!(m.tid, tid);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m)), (third, 1));
    m.after_syscall(&mut r, 64, 201, true).unwrap();
    assert_eq!((m.tid, batches(&m), turns(&m)), (1, 2, 0));
}

#[cfg(not(any(feature = "baseline-batch", feature = "baseline-rotation")))]
#[test]
fn worker_limit_does_not_grant_extra_leader_turns() {
    let mut fs = Store::new();
    let (mut m, _stream, mut r, tid) = launch(&mut fs);
    m.service_display();
    let limit = if cfg!(feature = "extended-batch") { 256 } else { 128 };
    for count in 1..=limit {
        yield_now(&mut m, &mut r);
        assert_eq!(m.tid, tid);
        m.after_syscall(&mut r, 64, 39, true).unwrap();
        assert_eq!((m.tid, batches(&m), turns(&m)), (1, count, 0));
    }
    yield_now(&mut m, &mut r);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m), turns(&m)), (tid, limit, 0));
}

#[cfg(not(any(feature = "baseline-batch", feature = "baseline-rotation")))]
#[test]
fn worker_handoffs_cannot_restart_on_a_new_connection() {
    let mut fs = Store::new();
    let (mut m, first, mut r, tid) = launch(&mut fs);
    m.service_display();
    m.display
        .as_mut()
        .unwrap()
        .frame
        .metrics
        .as_mut()
        .unwrap()
        .batch_handoffs = WORKER_HANDOFF_LIMIT - 1;
    yield_now(&mut m, &mut r);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m)), (1, WORKER_HANDOFF_LIMIT));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let _second = connect(&mut m, p).unwrap();
    drop(first);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    yield_now(&mut m, &mut r);
    m.after_syscall(&mut r, 64, 39, true).unwrap();
    assert_eq!((m.tid, batches(&m), turns(&m)), (tid, WORKER_HANDOFF_LIMIT, 0));
}
