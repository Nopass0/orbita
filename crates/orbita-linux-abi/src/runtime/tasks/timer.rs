//! Timer rotation keeps runnable threads in order. A sleeping peer need
//! not force a round trip through another root or the local thread queue.
use super::*;
use crate::store::Store;

#[test]
fn ticking_with_only_a_futex_waiter_needs_no_spare_queue_entry() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    r.ymm_hi.fill(0x11);
    let sibling = m.thread(&r, [0x90100, p + 4096, 0, 0, p + 64, 0]).unwrap();
    m.futex([p, 128, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, sibling);
    assert_eq!(r.ymm_hi, [0x11; 256]);

    m.tasks.pending.shrink_to_fit();
    assert_eq!(m.tasks.pending.capacity(), 1);
    m.local.set_name(b"worker");
    m.clear_tid = p + 128;
    r.rax = 42;
    r.fpu[48] = 123;
    r.ymm_hi.fill(0x22);
    for _ in 0..100 {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tasks.pending.capacity(), 1);
        assert_eq!(m.tasks.pending[0].tid, 1);
        assert_eq!(
            (m.tid, r.rax, r.fs_base, r.fpu[48]),
            (sibling, 42, p + 64, 123)
        );
        assert_eq!(&m.local.name[..6], b"worker");
        assert_eq!(m.clear_tid, p + 128);
        assert!(!m.scheduler_parked && !m.tasks.take_io_retry());
    }

    assert_eq!(m.futex([p, 129, 1, 0, 0, 0]), Ok(1));
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax, r.fs_base, m.clear_tid), (1, 0, 0, 0));
    assert_eq!(r.ymm_hi, [0x11; 256]);
    assert_eq!(m.tasks.pending.capacity(), 1);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(r.ymm_hi, [0x22; 256]);
    assert_eq!(
        (m.tid, r.rax, r.fs_base, r.fpu[48]),
        (sibling, 42, p + 64, 123)
    );
    assert_eq!(&m.local.name[..6], b"worker");
    assert_eq!(m.clear_tid, p + 128);
}

#[test]
fn rotation_polls_every_waiter_and_places_the_interrupted_thread_last() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut spawn = |offset| m.thread(&r, [0x10100, p + offset, 0, 0, 0, 0]).unwrap();
    let (a, b, c) = (spawn(1024), spawn(2048), spawn(3072));
    m.tasks.pending[0].wait = Some(Block::Sleep(Instant::now() + Duration::from_secs(60)));
    m.tasks.pending[2].wait = Some(Block::Sleep(Instant::now()));
    m.tasks.pending.shrink_to_fit();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, b);
    assert_eq!(m.tasks.pending.capacity(), 3);
    assert_eq!(m.tasks.pending[0].tid, a);
    assert!(m.tasks.pending[1].wait.is_none());
    assert_eq!(m.tasks.pending[1].tid, c);
    assert_eq!(m.tasks.pending[2].tid, 1);

    m.tasks.notify(a, 1 << 9);
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax as i64), (a, -4));
    for expected in [c, 1, b, a].into_iter().cycle().take(40) {
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.tid, expected);
    }
}

#[test]
fn signal_wait_wakes_for_the_requested_signal_and_preserves_a_masked_one() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    m.vm.put(p, (1 << 9) | (1 << 11)).unwrap();
    r.rax = 14;
    m.signal_call(&mut r, [0, p, 0, 8, 0, 0]).unwrap();
    m.wait_signal(1 << 9, p + 64, None);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, sibling);
    m.tasks.notify(1, 1 << 11);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, sibling);
    m.tasks.notify(1, 1 << 9);
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax), (1, 10));
    assert_eq!(m.u32_at(p + 64), Ok(10));
    assert_eq!(m.local.consume(1 << 11, 0, &m.family, &mut m.vm), Ok(Some(12)));
}

#[test]
fn retaining_a_thread_checks_rseq_poll_permissions_and_the_execution_deadline() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let sibling = m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    let fd = m.event_syscall(290, [0; 6]).unwrap();
    m.vm.put(p, fd | (1 << 32)).unwrap();
    assert_eq!(m.event_syscall(271, [p, 1, 0, 0, 0, 0]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, sibling);

    let at = p + 4096;
    m.rseq(at, 32, 0, 0x5305_3053).unwrap();
    m.vm.put(at + 8, at + 128).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, sibling);
    assert_eq!(m.vm.word(at + 8), Ok(0));

    // A cached result for this ppoll would hide the loss of write access.
    m.vm.protect(p, 4096, 1).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, r.rax as i64), (1, -14));
    assert!(!m.tasks.take_io_retry());
    m.expires = Some(Instant::now());
    assert_eq!(
        m.rotate(&mut r, true),
        Err(super::super::EXECUTION_TIMEOUT.into())
    );
    assert_eq!(m.tasks.pending.len(), 2);
}

#[test]
fn yielding_to_a_ready_reader_retries_its_syscall_exactly_once() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pair = m.vm.word(p).unwrap();
    let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    r.rdi = pair & u64::from(u32::MAX);
    r.rsi = p + 16;
    r.rdx = 1;
    let args = [r.rdi, r.rsi, r.rdx, 0, 0, 0];
    assert_eq!(m.files(0, args), Err(11));
    assert!(m.defer_local_io(0, args));
    m.rotate(&mut r, false).unwrap();
    m.yield_thread();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, sibling);
    assert!(!m.tasks.take_io_retry());

    assert_eq!(m.events.write((pair >> 32) as i32, b"x", 1), Ok(1));
    m.yield_thread();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(
        (m.tid, r.rax, r.rdi, r.rsi, r.rdx),
        (1, 0, args[0], p + 16, 1)
    );
    assert!(m.tasks.take_io_retry());
    assert!(!m.tasks.take_io_retry());
    assert_eq!(m.files(0, args), Ok(1));
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"x");
}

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
            let (tasks, _, _) = m.family.direct_child(child).unwrap();
            tasks.signal_from_parent(1 << 9, 1, 1000).unwrap();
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
