//! The parent blocks SIGCHLD outside its poll and reaps after the handler.
use super::*;
use crate::store::Store;

const CHLD: u64 = 1 << 16;
const EINTR: u64 = (-4i64) as u64;

fn parent(fs: &mut Store) -> (Machine<'_>, Registers, u64) {
    let mut m = Machine::new(fs, false);
    let p = m.vm.allocate(0x6000, 4096, 3).unwrap();
    let mut r = Registers {
        rsp: p + 0x6000,
        rip: p + 0x400,
        ..Default::default()
    };
    m.vm.put(p, p + 0x200).unwrap();
    m.vm.put(p + 8, 4).unwrap(); // SA_SIGINFO
    m.vm.put(p + 16, p + 0x210).unwrap();
    r.rax = 13;
    m.signal_call(&mut r, [17, p, 0, 8, 0, 0]).unwrap();
    m.vm.put(p + 32, CHLD).unwrap();
    r.rax = 14;
    m.signal_call(&mut r, [0, p + 32, 0, 8, 0, 0]).unwrap();
    assert_eq!(m.local.mask, CHLD);
    m.network(53, [1, 5, 0, p + 96, 0, 0]).unwrap();
    let fd = m.vm.word(p + 96).unwrap() & 0xffff_ffff;
    m.vm.put(p + 80, fd | (1 << 32)).unwrap(); // pollfd { fd, POLLIN, 0 }
    (m, r, p)
}

fn handle(m: &mut Machine<'_>, r: &mut Registers, id: u64) {
    assert_eq!(r.rax, EINTR);
    m.deliver(r).unwrap();
    assert_eq!(r.rdi, 17);
    assert_eq!(m.vm.word(r.rsi + 16).unwrap() as u32, id as u32);
    assert_eq!(m.vm.word(r.rsi + 24).unwrap() as u32, 19);
    assert_eq!(m.vm.word(r.rdx + UC_SIGMASK as u64), Ok(CHLD));
    r.rsp += 8;
    assert_eq!(m.return_signal(r), Ok(EINTR));
    assert_eq!(m.local.mask, CHLD);
    assert!(m.local.poll_restore.is_none());
}

#[test]
fn parked_ppoll_wakes_for_a_child_and_wait4_still_reaps_it() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = parent(&mut fs);
    let id = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.vm.put(p + 48, 1).unwrap();
    r.rax = m
        .event_syscall(271, [p + 80, 1, p + 48, p + 40, 8, 0])
        .unwrap();
    assert_eq!(m.local.mask, 0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    m.exit = Some(19);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    handle(&mut m, &mut r, id);
    assert_eq!(m.wait4([id, p + 256, 0, 0, 0, 0]), Ok(id));
    assert_eq!(m.vm.word(p + 256), Ok(19 << 8));
    assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Err(10));
}

#[test]
fn pending_child_interrupts_ppoll_and_blocking_epoll_with_temporary_unblock() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = parent(&mut fs);
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p + 64, 1).unwrap();
    for (nr, args) in [
        (271, [p + 80, 1, p + 48, p + 40, 8, 0]),
        (271, [p + 80, 1, 0, p + 40, 8, 0]),
        (281, [ep, p + 80, 1, 1000, p + 40, 8]),
        (441, [ep, p + 80, 1, p + 64, p + 40, 8]),
    ] {
        m.local.child_exit(123, 19 << 8);
        assert_eq!(m.event_syscall(nr, args), Err(4));
        r.rax = EINTR;
        handle(&mut m, &mut r, 123);
    }
}

#[test]
fn invalid_masks_timeouts_and_ready_fds_preserve_the_original_mask() {
    let mut fs = Store::new();
    let (mut m, _, p) = parent(&mut fs);
    let args = |set, size| [p + 80, 1, p + 48, set, size, 0];
    assert_eq!(m.event_syscall(271, args(p + 40, 4)), Err(22));
    assert_eq!(m.event_syscall(271, args(1, 8)), Err(14));
    assert_eq!(m.event_syscall(271, args(0, 4)), Ok(0));
    assert_eq!(m.event_syscall(271, args(p + 40, 8)), Ok(0));
    assert_eq!(m.local.mask, CHLD);
    assert!(m.local.poll_restore.is_none());

    let sender = m.vm.word(p + 96).unwrap() >> 32;
    m.network(44, [sender, p, 1, 0, 0, 0]).unwrap();
    m.local.child_exit(123, 19 << 8);
    assert_eq!(m.event_syscall(271, args(p + 40, 8)), Ok(1));
    assert_eq!(m.vm.word(p + 80).unwrap() >> 48, 1);
    assert_eq!(m.local.mask, CHLD);
    assert_eq!(m.local.pending, CHLD);
    assert!(m.local.poll_restore.is_none());
}

#[test]
fn a_default_ignored_signal_does_not_interrupt_a_poll() {
    let mut fs = Store::new();
    let (mut m, _, p) = parent(&mut fs);
    m.dispositions[16] = Action::default();
    m.local.child_exit(123, 19 << 8);
    assert_eq!(
        m.event_syscall(271, [p + 80, 1, p + 48, p + 40, 8, 0]),
        Ok(0)
    );
    assert_eq!(m.local.mask, CHLD);
    assert!(m.local.poll_restore.is_none());
}

#[test]
fn zero_time_epoll_does_not_consume_the_pending_child_signal() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = parent(&mut fs);
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.local.child_exit(123, 19 << 8);
    for (nr, timeout) in [(281, 0), (441, p + 48)] {
        assert_eq!(
            m.event_syscall(nr, [ep, p + 80, 1, timeout, p + 40, 8]),
            Ok(0)
        );
        assert_eq!(m.local.mask, CHLD);
        assert_eq!(m.local.pending, CHLD);
        assert!(m.local.poll_restore.is_none());
    }
    assert_eq!(
        m.event_syscall(271, [p + 80, 1, p + 48, p + 40, 8, 0]),
        Err(4)
    );
    r.rax = EINTR;
    handle(&mut m, &mut r, 123);
}

#[test]
fn a_child_packet_already_queued_at_exit_wins_over_the_signal() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = parent(&mut fs);
    let pair = m.vm.word(p + 96).unwrap();
    let id = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.vm.put(p + 48, 1).unwrap();
    let args = [p + 80, 1, p + 48, p + 40, 8, 0];
    r.rax = m.event_syscall(271, args).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    assert_eq!(m.network(44, [pair >> 32, p, 1, 0, 0, 0]), Ok(1));
    m.exit = Some(19);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(r.rax, 1);
    assert_eq!(m.vm.word(p + 80).unwrap() >> 48, 1);
    assert_eq!(m.local.mask, CHLD);
    assert_eq!(m.local.pending, CHLD);
    assert!(m.local.poll_restore.is_none());
    assert_eq!(m.files(0, [pair & 0xffff_ffff, p + 144, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.event_syscall(271, args), Err(4));
    r.rax = EINTR;
    handle(&mut m, &mut r, id);
    assert_eq!(m.wait4([id, p + 256, 0, 0, 0, 0]), Ok(id));
    assert_eq!(m.vm.word(p + 256), Ok(19 << 8));
}

#[test]
fn empty_nonblocking_probes_do_not_park_or_leak_the_temporary_mask() {
    let mut fs = Store::new();
    let (mut m, _, p) = parent(&mut fs);
    for _ in 0..3 {
        assert_eq!(m.event_syscall(7, [p + 80, 1, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(271, [p + 80, 1, p + 48, p + 40, 8, 0]), Ok(0));
        assert!(m.local.poll_restore.is_none());
        assert_eq!(m.local.mask, CHLD);
    }
}
