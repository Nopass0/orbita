//! Linux epoll identifies a registration by both the original descriptor
//! number and its open description, independently of dup and fd reuse.
use super::*;
use crate::store::Store;

fn ctl(
    m: &mut Machine<'_>,
    p: u64,
    ep: u64,
    op: u64,
    fd: u64,
    token: u64,
    mode: u32,
) -> Result<u64> {
    m.vm.put(p, u64::from(IN | mode)).unwrap();
    m.vm.put(p + 4, token).unwrap();
    m.event_syscall(233, [ep, op, fd, p, 0, 0])
}

fn take(m: &mut Machine<'_>, p: u64, ep: u64) -> Vec<u64> {
    let n = m.event_syscall(232, [ep, p, 4, 0, 0, 0]).unwrap();
    let mut tokens: Vec<_> = (0..n).map(|i| m.vm.word(p + 12 * i + 4).unwrap()).collect();
    tokens.sort_unstable();
    tokens
}

#[test]
fn reuse_preserves_independent_watches_until_the_last_alias_closes() {
    // Compared with Linux socketpair, pipe, eventfd and nested epoll.
    for mode in [0, EDGE, ONESHOT, EDGE | ONESHOT] {
        for kind in 0..4 {
            let mut fs = Store::new();
            let mut m = Machine::new(&mut fs, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let ep = m.event_syscall(291, [0; 6]).unwrap();
            let (fd, writer) = match kind {
                0 | 1 => {
                    if kind == 0 {
                        m.pipe(p, 0).unwrap();
                    } else {
                        m.network(53, [1, 1, 0, p, 0, 0]).unwrap();
                    }
                    let pair = m.vm.word(p).unwrap();
                    (pair & 0xffff_ffff, pair >> 32)
                }
                2 => (m.event_syscall(290, [0; 6]).unwrap(), 0),
                _ => {
                    let inner = m.event_syscall(291, [0; 6]).unwrap();
                    let counter = m.event_syscall(290, [0; 6]).unwrap();
                    ctl(&mut m, p, inner, 1, counter, 88, 0).unwrap();
                    (inner, counter)
                }
            };
            let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
            ctl(&mut m, p, ep, 1, fd, 11, mode).unwrap();
            assert_eq!(ctl(&mut m, p, ep, 3, alias, 66, mode), Err(2));
            assert_eq!(ctl(&mut m, p, ep, 2, alias, 0, mode), Err(2));
            ctl(&mut m, p, ep, 1, alias, 22, mode).unwrap();
            let fresh = m.event_syscall(290, [0; 6]).unwrap();
            let replace = |m: &mut Machine<'_>, from, to| {
                assert_eq!(m.files(33, [from, to, 0, 0, 0, 0]), Ok(to));
            };
            replace(&mut m, fresh, fd);
            assert_eq!(ctl(&mut m, p, ep, 3, fd, 77, mode), Err(2));
            ctl(&mut m, p, ep, 1, fd, 33, mode).unwrap();
            let send = |m: &mut Machine<'_>, fd| {
                assert_eq!(m.events.write(fd as i32, &1u64.to_le_bytes(), 1), Ok(8));
            };
            send(&mut m, if kind == 2 { alias } else { writer });
            assert_eq!(take(&mut m, p, ep), [11, 22]);
            assert_eq!(
                take(&mut m, p, ep),
                if mode == 0 { vec![11, 22] } else { vec![] }
            );
            send(&mut m, fresh);
            assert_eq!(
                take(&mut m, p, ep),
                if mode == 0 {
                    vec![11, 22, 33]
                } else {
                    vec![33]
                }
            );
            replace(&mut m, alias, fd);
            assert_eq!(ctl(&mut m, p, ep, 1, fd, 11, mode), Err(17));
            ctl(&mut m, p, ep, 3, fd, 44, mode).unwrap();
            assert_eq!(
                take(&mut m, p, ep),
                if mode == 0 {
                    vec![22, 33, 44]
                } else {
                    vec![44]
                }
            );
            replace(&mut m, fresh, fd);
            replace(&mut m, fresh, alias);
            assert_eq!(
                take(&mut m, p, ep),
                if mode == 0 { vec![33] } else { vec![] }
            );
        }
    }
}

#[test]
fn moving_a_live_alias_preserves_nested_edge_state_and_timer_wakeups() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let counter = m.event_syscall(290, [1, 0, 0, 0, 0, 0]).unwrap();
    let inner = m.event_syscall(291, [0; 6]).unwrap();
    let outer = m.event_syscall(291, [0; 6]).unwrap();
    let copy = |m: &mut Machine<'_>, fd| m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
    let alias = copy(&mut m, counter);
    let nested = copy(&mut m, inner);
    ctl(&mut m, p, inner, 1, counter, 11, 0).unwrap();
    ctl(&mut m, p, outer, 1, inner, 22, EDGE).unwrap();
    assert_eq!(take(&mut m, p, outer), [22]);
    assert!(m.close_fd(counter as i32));
    assert!(m.close_fd(inner as i32));
    assert!(take(&mut m, p, outer).is_empty());
    assert_eq!(take(&mut m, p, nested), [11]);
    assert_eq!(m.events.write(alias as i32, &1u64.to_le_bytes(), 1), Ok(8));
    assert_eq!(take(&mut m, p, outer), [22]);
    assert!(m.close_fd(alias as i32));
    let timer = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
    m.vm.put(p + 80, 120).unwrap();
    m.event_syscall(286, [timer, 0, p + 64, 0, 0, 0]).unwrap();
    ctl(&mut m, p, nested, 1, timer, 33, 0).unwrap();
    let remaining = copy(&mut m, timer);
    assert!(m.close_fd(timer as i32));
    let request = Waiting {
        ep: outer as i32,
        address: p + 128,
        count: 1,
        deadline: None,
    };
    let now = Instant::now();
    assert_eq!(
        m.events.poll_wake(&m.vm, request, now),
        Some(now + Duration::from_millis(8))
    );
    assert!(m.close_fd(remaining as i32));
    assert_eq!(m.events.poll_wake(&m.vm, request, now), None);
}

#[test]
fn separate_opens_of_one_process_do_not_count_as_duplicates() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    let a = m.pidfd_open(1, 0).unwrap();
    let b = m.pidfd_open(1, 0).unwrap();
    ctl(&mut m, p, ep, 1, a, 11, 0).unwrap();
    assert!(m.close_fd(a as i32));
    assert_eq!(m.files(33, [b, a, 0, 0, 0, 0]), Ok(a));
    assert_eq!(ctl(&mut m, p, ep, 3, a, 22, 0), Err(2));
    assert_eq!(ctl(&mut m, p, ep, 1, a, 22, 0), Ok(0));
}

#[test]
fn redirecting_many_watches_preserves_the_per_queue_ceiling() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    let a = m.event_syscall(290, [0; 6]).unwrap();
    let b = m.event_syscall(290, [0; 6]).unwrap();
    // Reuse a changing number for both open descriptions. The original
    // aliases keep every registration alive after the temporary fd closes.
    for source in [a, b] {
        for fd in 16..16 + super::super::DESCRIPTOR_LIMIT / 2 {
            assert_eq!(m.files(33, [source, fd, 0, 0, 0, 0]), Ok(fd));
            ctl(&mut m, p, ep, 1, fd, fd, 0).unwrap();
            assert!(m.close_fd(fd as i32));
        }
    }
    assert_eq!(ctl(&mut m, p, ep, 1, a, 77, 0), Err(28));
    assert!(m.close_fd(b as i32));
    assert_eq!(ctl(&mut m, p, ep, 1, a, 77, 0), Ok(0));
}

#[test]
fn closing_or_losing_a_rebound_source_in_a_clone_does_not_change_the_parent() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    let second = m.files(32, [ep, 0, 0, 0, 0, 0]).unwrap();
    let fd = m.event_syscall(290, [0; 6]).unwrap();
    let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
    ctl(&mut m, p, ep, 1, fd, 11, 0).unwrap();
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(33, [alias, fd, 0, 0, 0, 0]), Ok(fd));

    let mut child = m.events.clone();
    child.close(alias as i32);
    assert_eq!(child.control(&m.vm, second as i32, 2, fd as i32, 0), Ok(0));
    assert_eq!(child.control(&m.vm, ep as i32, 2, fd as i32, 0), Err(2));

    // Even an inconsistent copy must reject a stale alias before changing
    // the registration. A normal close updates the key as shown above.
    let mut incomplete = m.events.clone();
    let missing = incomplete.0.remove(&(alias as i32)).unwrap();
    assert_eq!(
        incomplete.control(&m.vm, second as i32, 2, fd as i32, 0),
        Err(9)
    );
    incomplete.0.insert(alias as i32, missing);
    assert_eq!(incomplete.control(&m.vm, ep as i32, 2, fd as i32, 0), Ok(0));

    assert_eq!(m.events.write(fd as i32, &1u64.to_le_bytes(), 1), Ok(8));
    assert_eq!(take(&mut m, p, second), [11]);
    assert_eq!(ctl(&mut m, p, ep, 2, fd, 0, 0), Ok(0));
    assert!(take(&mut m, p, second).is_empty());
}
