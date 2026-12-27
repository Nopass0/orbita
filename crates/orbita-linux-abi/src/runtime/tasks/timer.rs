//! A timer still rotates runnable threads. The only avoided work is a
//! round trip through private address spaces with no possible wakeup.
use super::*;
use crate::store::Store;

fn park_reader(m: &mut Machine<'_>, r: &mut Registers, socket: bool) -> (u64, i32, u64) {
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    if socket {
        m.network(53, [1, 1, 0, p, 0, 0]).unwrap();
    } else {
        m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    }
    let pair = m.vm.word(p).unwrap();
    let writer = (pair >> 32) as i32;
    let child = m.fork_process(r, [17, 0, 0, 0, 0, 0]).unwrap();
    r.rax = child;
    m.rotate(r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert!(m.close_fd(writer));
    r.rdi = pair & u64::from(u32::MAX);
    r.rsi = p + 16;
    r.rdx = 1;
    let args = [r.rdi, r.rsi, r.rdx, 0, 0, 0];
    assert_eq!(m.files(0, args), Err(11));
    assert!(m.defer_local_io(0, args));
    m.rotate(r, false).unwrap();
    assert_eq!((m.family.pid(), m.family.exchanges), (1, 2));
    (child, writer, p)
}

fn rotate_until_write(socket: bool) {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let (child, writer, p) = park_reader(&mut m, &mut r, socket);
    let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    for tid in [sibling, 1].into_iter().cycle().take(100) {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.family.pid(), m.tid, m.family.exchanges), (1, tid, 2));
    }

    assert_eq!(m.events.write(writer, b"x", 1), Ok(1));
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), m.family.exchanges), (child, 3));
    assert!(m.tasks.take_io_retry());
    assert!(!m.tasks.take_io_retry());
    assert_eq!((r.rax, r.rsi, r.rdx), (0, p + 16, 1));
    let args = [r.rdi, r.rsi, r.rdx, 0, 0, 0];
    assert_eq!(m.files(0, args), Ok(1));
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"x");
    assert_eq!(m.files(0, args), Err(11));
}

#[test]
fn timers_rotate_local_threads_without_swapping_to_a_blocked_pipe_reader() {
    rotate_until_write(false);
}

#[test]
fn timers_rotate_local_threads_without_swapping_to_a_blocked_unix_stream_reader() {
    rotate_until_write(true);
}

#[test]
fn hangup_and_signal_take_effect_on_the_next_tick() {
    for (socket, hangup) in [(true, true), (false, true), (false, false)] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let (child, writer, _) = park_reader(&mut m, &mut r, socket);
        if hangup {
            assert!(m.close_fd(writer));
        } else {
            let (tasks, _) = m.family.direct_child(child).unwrap();
            tasks.signal_from_parent(1 << 9, 1).unwrap();
        }
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.family.pid(), m.family.exchanges), (child, 3));
        assert_eq!(m.tasks.take_io_retry(), hangup);
        if hangup {
            assert_eq!(m.files(0, [r.rdi, r.rsi, r.rdx, 0, 0, 0]), Ok(0));
        } else {
            assert_eq!(r.rax as i64, -4);
        }
    }
}

#[test]
fn forced_rotation_and_a_ready_process_behind_a_waiter_keep_queue_order() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    park_reader(&mut m, &mut r, false);
    m.family.rotate = true;
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), m.family.exchanges), (1, 4));
    m.yield_thread();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), m.family.exchanges), (1, 6));

    let other = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), other);
    // The pipe reader is first in the queue, then the runnable parent.
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), other);
}

#[test]
fn replacing_a_pipe_at_the_same_number_requires_the_full_poll() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let fd = m.vm.word(p).unwrap() as i32;
    assert!(m.defer_local_io(0, [fd as u64, p + 16, 1, 0, 0, 0]));
    let mut tasks = Tasks::forked(Registers::default(), Default::default(), 1, 0);
    tasks.pending[0].wait = m.tasks.wait.take();
    let now = Instant::now();
    assert!(tasks.blocked_at_tick(now, &m.events));
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let other = m.vm.word(p).unwrap() as i32;
    m.duplicate_fd(other, Some(fd), 0, false).unwrap();
    assert!(!tasks.blocked_at_tick(now, &m.events));
}

#[test]
fn timer_keeps_restart_and_expired_slice_handling_with_a_waiting_child() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let (child, writer, p) = park_reader(&mut m, &mut r, false);
    let at = p + 64;
    m.rseq(at, 32, 0, 0x5305_3053).unwrap();
    // Outside the critical section the preemption clears rseq_cs.
    m.vm.put(at + 8, p + 128).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.vm.word(at + 8), m.family.exchanges), (Ok(0), 2));
    m.slice_deadline = Some(Instant::now());
    m.rotate(&mut r, true).unwrap();
    assert!(m.scheduler_parked);
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.events.write(writer, b"x", 1), Err(9));
    m.slice_deadline = None;
    m.poll_runnable(&mut r).unwrap();
    assert_eq!(m.family.pid(), 1);
}

#[test]
fn only_unexpired_uninterrupted_waits_can_rule_out_a_process() {
    let events = super::super::events::Events::default();
    let now = Instant::now();
    let deadline = now + Duration::from_secs(1);
    assert!(!Tasks::default().blocked_at_tick(now, &events));
    let mut tasks = Tasks::forked(Registers::default(), Default::default(), 1, 0);
    assert!(!tasks.blocked_at_tick(now, &events));
    for wait in [
        Block::Sleep(deadline),
        Block::Futex {
            key: 8,
            mask: u32::MAX,
            timeout: Some(deadline),
        },
        Block::Pi {
            key: 8,
            timeout: Some(deadline),
        },
    ] {
        tasks.pending[0].wait = Some(wait);
        assert!(tasks.blocked_at_tick(now, &events));
        assert!(!tasks.blocked_at_tick(deadline, &events));
    }
    tasks.pending[0].wait = Some(Block::Futex {
        key: 8,
        mask: 1,
        timeout: None,
    });
    assert!(tasks.blocked_at_tick(deadline, &events));
    assert_eq!(tasks.wake(8, 1, 1), 1);
    assert!(!tasks.blocked_at_tick(now, &events));
}
