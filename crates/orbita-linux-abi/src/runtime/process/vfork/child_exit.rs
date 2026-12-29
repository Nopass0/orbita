//! x86-64 SIGCHLD, waitid and pidfd behavior for short-lived helpers.
use super::*;

fn install(m: &mut Machine<'_>, p: u64, handler: u64, flags: u64) {
    let mut r = Registers::default();
    m.vm.put(p, handler).unwrap();
    m.vm.put(p + 8, flags).unwrap();
    m.vm.put(p + 32, 1 << (SIGCHLD - 1)).unwrap();
    r.rax = 14;
    assert_eq!(m.syscall(&mut r, [2, p + 32, 0, 8, 0, 0]), Ok(0));
    r.rax = 13;
    assert_eq!(m.syscall(&mut r, [SIGCHLD, p, 0, 8, 0, 0]), Ok(0));
}

#[test]
fn waitability_and_blocked_notification_follow_the_parent_disposition() {
    // SIG_DFL remains waitable. SA_NOCLDWAIT still sends SIGCHLD unless
    // the disposition is explicitly SIG_IGN.
    for (handler, flags, waitable, notify) in [
        (0, 0, true, true),
        (1, 0, false, false),
        (0, 2, false, true),
        (0x1000, 2, false, true),
        (1, 2, false, false),
    ] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        install(&mut m, p, handler, flags);
        let child = m
            .fork_process(&r, [SIGCHLD | PIDFD, 0, p + 64, 0, 0, 0])
            .unwrap();
        let fd = m.vm.word(p + 64).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);
        // The child's own action must not override its parent's choice.
        install(&mut m, p, u64::from(waitable), 0);
        m.exit = Some(17);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        m.vm.put(p + 72, fd | (1 << 32)).unwrap();
        assert_eq!(m.event_syscall(7, [p + 72, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(
            m.vm.word(p + 72).unwrap() >> 48,
            if waitable { 1 } else { 17 }
        );
        let result = if waitable { Ok(0) } else { Err(10) };
        assert_eq!(m.waitid([3, fd, p + 128, 4 | 0x0100_0000, 0, 0]), result);
        assert_eq!(m.waitid([1, child, p + 128, 4, 0, 0]), result);
        if waitable {
            assert_eq!(m.vm.word(p + 152), Ok(17));
        }
        assert!(m.family.zombies.is_empty());
        assert!(m.family.pidfds.is_empty());
        assert_eq!(m.pidfd_open(child, 0), Err(3));
        assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Err(10));
        r.rax = 128;
        let signal = m.syscall(&mut r, [p + 32, p + 256, p + 48, 8, 0, 0]);
        assert_eq!(signal, if notify { Ok(SIGCHLD) } else { Err(11) });
        if notify {
            assert_eq!(m.vm.word(p + 264), Ok(1));
            assert_eq!(m.vm.word(p + 272), Ok(child | 1000 << 32));
            assert_eq!(m.vm.word(p + 280), Ok(17));
        }
    }
}

#[test]
fn parked_parent_with_ignored_children_can_resume_vfork_and_launch_again() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let parent = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), parent);
    m.limits[6].0 = 3;
    install(&mut m, p, 1, 0);
    for _ in 0..4 {
        let child = m.fork_process(&r, [SPAWN, p + 4096, 0, 0, 0, 0]).unwrap();
        r.rax = child;
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);
        install(&mut m, p, 0, 0);
        m.exit = Some(1);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.family.pid(), r.rax), (parent, child));
        assert_eq!(m.waitid([1, child, 0, 4, 0, 0]), Err(10));
        assert!(m.family.zombies.is_empty());
    }
    m.exit = Some(2);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.wait4([parent, p, 0, 0, 0, 0]), Ok(parent));
    assert_eq!(m.vm.word(p), Ok(2 << 8));
}
