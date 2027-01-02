//! A nested epoll watch sees the inner queue as a readable descriptor.
//! Only waiting on the inner queue may return or consume its records.
use super::*;
use crate::store::Store;

fn watch(m: &mut Machine<'_>, p: u64, ep: u64, fd: u64, flags: u32, data: u64) -> Result<u64> {
    m.vm.put(p, u64::from(flags)).unwrap();
    m.vm.put(p + 4, data).unwrap();
    m.event_syscall(233, [ep, 1, fd, p, 0, 0])
}

fn wait(m: &mut Machine<'_>, p: u64, ep: u64) -> Option<(u32, u64)> {
    match m.event_syscall(232, [ep, p + 128, 1, 0, 0, 0]).unwrap() {
        0 => None,
        1 => Some((
            m.vm.word(p + 128).unwrap() as u32,
            m.vm.word(p + 132).unwrap(),
        )),
        _ => panic!("only one event fits"),
    }
}

#[test]
fn shared_counter_rearms_both_edges_without_visiting_any_epoll_queue_during_io() {
    // The same sequence on Linux uses two nested EPOLLET queues.
    for semaphore in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let flags = 0x800 | u64::from(semaphore);
        let fd = m.event_syscall(290, [0, flags, 0, 0, 0, 0]).unwrap();
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let inner = m.event_syscall(291, [0; 6]).unwrap();
        let outer = m.event_syscall(291, [0; 6]).unwrap();
        watch(&mut m, p, inner, fd, IN | OUT | EDGE, 11).unwrap();
        watch(&mut m, p, outer, inner, IN | EDGE, 22).unwrap();
        let receive = |m: &mut Machine<'_>, mask| {
            assert_eq!(wait(m, p, outer), Some((IN, 22)));
            assert_eq!(wait(m, p, outer), None);
            assert_eq!(wait(m, p, inner), Some((mask, 11)));
            assert_eq!(wait(m, p, inner), None);
            assert_eq!(wait(m, p, outer), None);
        };
        let Some(Source::Queue(queue)) = m.events.0.get(&(inner as i32)).cloned() else {
            panic!("missing inner queue");
        };
        receive(&mut m, OUT);
        for (writer, reader) in [(fd, alias), (alias, fd)] {
            let n = if semaphore { 2 } else { u64::MAX - 1 };
            {
                // An eager reset would try to borrow the queue mutably.
                let _held = queue.borrow();
                assert_eq!(m.events.write(writer as i32, &n.to_le_bytes(), 1), Ok(8));
            }
            receive(&mut m, if semaphore { IN | OUT } else { IN });
            assert_eq!(
                m.events
                    .write(writer as i32, &(u64::MAX - 1).to_le_bytes(), 1),
                Err(11)
            );
            assert_eq!(wait(&mut m, p, outer), None);
            assert_eq!(wait(&mut m, p, inner), None);
            let read = [reader, p + 64, 8, 0, 0, 0];
            if semaphore {
                assert_eq!(m.files(0, read), Ok(8));
                assert_eq!(m.vm.word(p + 64), Ok(1));
                receive(&mut m, IN | OUT);
            }
            {
                let _held = queue.borrow();
                assert_eq!(m.files(0, read), Ok(8));
            }
            assert_eq!(m.vm.word(p + 64), Ok(if semaphore { 1 } else { n }));
            receive(&mut m, OUT);
        }
    }
}

#[test]
fn outer_wait_and_poll_never_consume_or_disclose_the_inner_edge() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let counter = m.event_syscall(290, [0; 6]).unwrap();
    let inner = m.event_syscall(291, [0; 6]).unwrap();
    let middle = m.event_syscall(291, [0; 6]).unwrap();
    let outer = m.event_syscall(291, [0; 6]).unwrap();
    let alias = m.files(32, [inner, 0, 0, 0, 0, 0]).unwrap();
    watch(&mut m, p, middle, alias, IN | RDNORM, 22).unwrap();
    watch(&mut m, p, outer, middle, IN, 33).unwrap();
    watch(&mut m, p, inner, counter, IN | EDGE, 11).unwrap();
    assert_eq!(wait(&mut m, p, outer), None);
    m.events
        .write(counter as i32, &1u64.to_le_bytes(), 1)
        .unwrap();
    let slot = outer | (u64::from(IN | RDNORM) << 32);
    m.vm.put(p + 32, slot).unwrap();
    assert_eq!(m.event_syscall(7, [p + 32, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p + 32).unwrap() >> 48, u64::from(IN | RDNORM));
    for _ in 0..2 {
        assert_eq!(wait(&mut m, p, outer), Some((IN, 33)));
    }
    for _ in 0..2 {
        assert_eq!(wait(&mut m, p, middle), Some((IN | RDNORM, 22)));
    }
    assert_eq!(wait(&mut m, p, inner), Some((IN, 11)));
    for ep in [outer, middle, inner] {
        assert_eq!(wait(&mut m, p, ep), None);
    }
    assert_eq!(m.event_syscall(7, [p + 32, 1, 0, 0, 0, 0]), Ok(0));
}

#[test]
fn a_second_write_is_a_fresh_outer_edge_but_cannot_reenable_oneshot() {
    // Same actions on Linux eventfd + epoll. w = write, i/o = inner/outer wait.
    for (mode, expected) in [
        (
            0,
            [
                true, true, true, true, true, false, true, true, false, true, true,
            ],
        ),
        (
            EDGE,
            [
                true, false, false, true, true, false, true, true, false, true, false,
            ],
        ),
        (
            ONESHOT,
            [
                true, false, false, false, true, false, false, true, false, false, false,
            ],
        ),
    ] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let inner = m.event_syscall(291, [0; 6]).unwrap();
        let outer = m.event_syscall(291, [0; 6]).unwrap();
        let counter = m.event_syscall(290, [0; 6]).unwrap();
        watch(&mut m, p, inner, counter, IN | EDGE, 1).unwrap();
        watch(&mut m, p, outer, inner, IN | mode, 2).unwrap();
        let mut seen = Vec::new();
        for action in b"wooowoiowoiowoo" {
            if *action == b'w' {
                m.events
                    .write(counter as i32, &1u64.to_le_bytes(), 1)
                    .unwrap();
            } else {
                let ep = if *action == b'i' { inner } else { outer };
                seen.push(wait(&mut m, p, ep).is_some());
            }
        }
        assert_eq!(seen, expected, "mode {mode}");
    }
}

#[test]
fn reject_cycles_aliases_and_the_fifth_link_in_both_insertion_orders() {
    for reverse in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let mut queues = [0; 8];
        for ep in &mut queues {
            *ep = m.event_syscall(291, [0; 6]).unwrap();
        }
        let alias = m.files(32, [queues[0], 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(watch(&mut m, p, alias, queues[0], IN, 0), Err(22));
        for step in 1..8 {
            let i = if reverse { 8 - step } else { step };
            let expected = if step == 5 { Err(40) } else { Ok(0) };
            assert_eq!(watch(&mut m, p, queues[i], queues[i - 1], IN, 0), expected);
        }
        assert_eq!(watch(&mut m, p, alias, queues[2], IN, 0), Err(40));
        assert_eq!(watch(&mut m, p, queues[2], queues[1], IN, 0), Err(17));
        let counter = m.event_syscall(290, [1, 0, 0, 0, 0, 0]).unwrap();
        watch(&mut m, p, alias, counter, IN, 0).unwrap();
        for (i, ep) in queues.iter().enumerate() {
            assert_eq!(
                wait(&mut m, p, *ep).is_some(),
                i <= if reverse { 2 } else { 4 }
            );
        }
    }
}

#[test]
fn the_outer_wait_uses_the_deadline_only_while_the_inner_timer_is_linked() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let timer = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
    let inner = m.event_syscall(291, [0; 6]).unwrap();
    let outer = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p + 80, 120).unwrap();
    assert_eq!(m.event_syscall(286, [timer, 0, p + 64, 0, 0, 0]), Ok(0));
    watch(&mut m, p, outer, inner, RDNORM, 2).unwrap();
    let request = Waiting {
        ep: outer as i32,
        address: p + 128,
        count: 1,
        deadline: None,
    };
    let now = Instant::now();
    assert_eq!(m.events.poll_wake(&m.vm, request, now), None);
    watch(&mut m, p, inner, timer, IN, 1).unwrap();
    let due = now + Duration::from_millis(8);
    assert_eq!(m.events.poll_wake(&m.vm, request, now), Some(due));
    m.vm.put(p + 32, outer | (u64::from(IN) << 32)).unwrap();
    let poll = Waiting {
        ep: -1,
        address: p + 32,
        ..request
    };
    assert_eq!(m.events.poll_wake(&m.vm, poll, now), Some(due));
    assert_eq!(m.event_syscall(233, [outer, 2, inner, 0, 0, 0]), Ok(0));
    assert_eq!(m.events.poll_wake(&m.vm, request, now), None);
}

const ENDPOINT: &[u8] = b"\x01\0/tmp/instance.sock\0";

fn local_fd(m: &mut Machine<'_>, kind: u64) -> u64 {
    m.network(41, [1, kind | 0x80800, 0, 0, 0, 0]).unwrap()
}

fn connect(m: &mut Machine<'_>, address: u64, kind: u64) -> Result<u64> {
    let fd = local_fd(m, kind);
    m.network(42, [fd, address, ENDPOINT.len() as u64, 0, 0, 0])
}

#[test]
fn listener_poll_matches_stream_and_seqpacket_before_and_after_listen() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = local_fd(&mut m, kind);
        let addr = p + 256;
        m.vm.write(addr, ENDPOINT).unwrap();
        let probe = |m: &mut Machine<'_>, flags: u32| {
            m.vm.put(p, fd | (u64::from(flags) << 32)).unwrap();
            let count = m.event_syscall(7, [p, 1, 0, 0, 0, 0]).unwrap();
            let mask = (m.vm.word(p).unwrap() >> 48) as u32;
            assert_eq!(count, u64::from(mask != 0));
            mask
        };
        let all = IN | OUT | RDNORM | WRNORM;
        assert_eq!(probe(&mut m, all), OUT | WRNORM | HUP);
        assert_eq!(
            m.network(49, [fd, addr, ENDPOINT.len() as u64, 0, 0, 0]),
            Ok(0)
        );
        assert_eq!(probe(&mut m, all), OUT | WRNORM | HUP);
        assert_eq!(m.network(50, [fd, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(probe(&mut m, all), 0);
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        watch(&mut m, p, ep, fd, RDNORM, 42).unwrap();
        assert_eq!(connect(&mut m, addr, kind), Ok(0));
        assert_eq!(probe(&mut m, all), IN | RDNORM);
        assert_eq!(probe(&mut m, RDNORM), RDNORM);
        assert_eq!(wait(&mut m, p, ep), Some((RDNORM, 42)));
        assert_eq!(wait(&mut m, p, ep), Some((RDNORM, 42)));
        m.network(43, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(wait(&mut m, p, ep), None);
    }
}

#[test]
fn listener_new_connections_rearm_nested_edges_with_a_pending_backlog() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let addr = p + 256;
        m.vm.write(addr, ENDPOINT).unwrap();
        let server = local_fd(&mut m, kind);
        m.network(49, [server, addr, ENDPOINT.len() as u64, 0, 0, 0])
            .unwrap();
        m.network(50, [server, 1, 0, 0, 0, 0]).unwrap();
        let alias = m.files(32, [server, 0, 0, 0, 0, 0]).unwrap();
        let inner = m.event_syscall(291, [0; 6]).unwrap();
        let outer = m.event_syscall(291, [0; 6]).unwrap();
        let once = m.event_syscall(291, [0; 6]).unwrap();
        watch(&mut m, p, inner, server, IN | EDGE, 11).unwrap();
        watch(&mut m, p, outer, inner, IN | EDGE, 22).unwrap();
        watch(&mut m, p, once, server, IN | ONESHOT, 33).unwrap();
        for index in 0..3 {
            assert_eq!(connect(&mut m, addr, kind), Ok(0));
            assert_eq!(wait(&mut m, p, outer), Some((IN, 22)), "arrival {index}");
            assert_eq!(wait(&mut m, p, inner), Some((IN, 11)));
            assert_eq!(wait(&mut m, p, once), (index == 0).then_some((IN, 33)));
            assert_eq!(wait(&mut m, p, inner), None);
            assert_eq!(wait(&mut m, p, outer), None);
            if index == 1 {
                // No wake on a refused attempt. Drain both through the alias
                // without letting a poll observe the transient empty queue.
                assert_eq!(connect(&mut m, addr, kind), Err(11));
                assert_eq!(wait(&mut m, p, outer), None);
                assert_eq!(wait(&mut m, p, inner), None);
                for _ in 0..2 {
                    m.network(288, [alias, 0, 0, 0x80800, 0, 0]).unwrap();
                }
            }
        }
    }
}

#[test]
fn listener_accept_through_a_duplicate_preserves_a_following_edge() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let addr = p + 256;
    m.vm.write(addr, ENDPOINT).unwrap();
    let server = local_fd(&mut m, 1);
    m.network(49, [server, addr, ENDPOINT.len() as u64, 0, 0, 0])
        .unwrap();
    m.network(50, [server, 4, 0, 0, 0, 0]).unwrap();
    let alias = m.files(32, [server, 0, 0, 0, 0, 0]).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    watch(&mut m, p, ep, server, IN | EDGE, 11).unwrap();
    for _ in 0..2 {
        for _ in 0..2 {
            connect(&mut m, addr, 1).unwrap();
        }
        assert_eq!(wait(&mut m, p, ep), Some((IN, 11)));
        assert_eq!(wait(&mut m, p, ep), None);
        for _ in 0..2 {
            m.network(43, [alias, 0, 0, 0, 0, 0]).unwrap();
        }
    }
}

#[test]
fn listener_backlog_bounds_initial_and_subsequent_arrivals() {
    for kind in [1, 5] {
        for (backlog, slots) in [
            (0, 1),
            (1, 2),
            (2, 3),
            (8, 9),
            (127, 128),
            (128, 128),
            (u64::MAX, 128),
        ] {
            let mut fs = Store::new();
            let mut m = Machine::new(&mut fs, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let addr = p + 256;
            m.vm.write(addr, ENDPOINT).unwrap();
            let server = local_fd(&mut m, kind);
            m.network(49, [server, addr, ENDPOINT.len() as u64, 0, 0, 0])
                .unwrap();
            m.network(50, [server, backlog, 0, 0, 0, 0]).unwrap();
            for _ in 0..slots {
                connect(&mut m, addr, kind).unwrap();
            }
            let ep = m.event_syscall(291, [0; 6]).unwrap();
            watch(&mut m, p, ep, server, IN | RDNORM | EDGE, 55).unwrap();
            assert_eq!(wait(&mut m, p, ep), Some((IN | RDNORM, 55)));
            assert_eq!(connect(&mut m, addr, kind), Err(11));
            assert_eq!(wait(&mut m, p, ep), None);
            m.network(43, [server, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(connect(&mut m, addr, kind), Ok(0));
            assert_eq!(wait(&mut m, p, ep), Some((IN | RDNORM, 55)));
        }
    }
}
