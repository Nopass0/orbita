//! Boundaries compared against Linux x86-64 AF_UNIX SOCK_SEQPACKET.
use super::*;

fn passcred(m: &mut Machine<'_>, p: u64, fd: u64) {
    m.vm.put(p + 192, 1).unwrap();
    m.network(54, [fd, 1, 16, p + 192, 4, 0]).unwrap();
}

#[test]
fn peeking_a_child_message_only_installs_complete_rights() {
    let mut fs = Store::new();
    let (mut m, p) = setup(&mut fs);
    passcred(&mut m, p, 4);
    let mut r = crate::runtime::Registers::default();
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.message(3, p, 0, true), Ok(4));
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));

    // The creator of an inherited socket is independent of each sender.
    m.vm.put(p + 192, 12).unwrap();
    m.network(55, [4, 1, 17, p + 200, p + 192, 0]).unwrap();
    assert_eq!(
        m.vm.read(p + 200, 12).unwrap(),
        credentials(1, (1000, 1000))
    );
    let cred = credentials(child as u32, (1000, 1000));
    for n in [
        0u64, 15, 16, 17, 19, 24, 27, 28, 29, 30, 31, 32, 48, 51, 52, 53, 56,
    ] {
        m.vm.put(p + 40, n).unwrap();
        m.vm.write(p + 64, &[0xaa; 64]).unwrap();
        assert_eq!(m.message(4, p, MSG_CMSG_CLOEXEC | 2, false), Ok(4));
        let used = match n {
            0..=15 => 0,
            16..=31 => n,
            32..=51 => 32,
            _ => n,
        };
        let flags = MSG_CMSG_CLOEXEC | if n < 52 { u64::from(MSG_CTRUNC) } else { 0 };
        assert_eq!(m.vm.word(p + 40), Ok(used));
        assert_eq!(m.vm.word(p + 48), Ok(flags));
        assert_eq!(m.vm.read(p + 64 + used, 1).unwrap(), [0xaa]);
        if n >= 16 {
            assert_eq!(m.vm.word(p + 64), Ok(n.min(28)));
            assert_eq!(m.vm.word(p + 72), Ok(1 | 2 << 32));
            let count = n.min(28) as usize - 16;
            assert_eq!(m.vm.read(p + 80, count).unwrap(), &cred[..count]);
        }
        if n >= 52 {
            assert_eq!(m.vm.word(p + 96), Ok(20));
            assert_eq!(m.vm.word(p + 104), Ok(1 | 1 << 32));
            let fd = m.vm.word(p + 112).unwrap() & 0xffff_ffff;
            assert_eq!(fd, 7);
            assert!(m.fds[&7].cloexec);
            m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        }
        assert_eq!(m.fds.len(), 7);
    }
    m.vm.put(p + 40, 56).unwrap();
    assert_eq!(m.message(4, p, MSG_CMSG_CLOEXEC, false), Ok(4));
    assert_eq!(m.vm.word(p + 48), Ok(MSG_CMSG_CLOEXEC));
    assert_eq!(m.vm.word(p + 112), Ok(7));
    assert_eq!(m.message(4, p, 0, false), Err(11));
}

#[test]
fn enabling_passcred_late_cannot_recover_uncollected_credentials() {
    for (before, explicit) in [(false, false), (true, false), (false, true)] {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        if before {
            passcred(&mut m, p, 3);
        }
        let own = credentials(1, (1000, 1000));
        if explicit {
            // The rights record is followed by an explicit SCM_CREDENTIALS.
            m.vm.put(p + 40, 56).unwrap();
            m.vm.put(p + 88, 28).unwrap();
            m.vm.put(p + 96, 1 | 2 << 32).unwrap();
            m.vm.write(p + 104, &credentials(9, (1000, 1000))).unwrap();
            assert_eq!(m.message(3, p, 0, true), Err(1));
            assert_eq!(m.message(4, p, 0, false), Err(11));
            m.vm.write(p + 104, &own).unwrap();
        }
        assert_eq!(m.message(3, p, 0, true), Ok(4));
        passcred(&mut m, p, 4);
        m.vm.put(p + 40, 56).unwrap();
        assert_eq!(m.message(4, p, 0, false), Ok(4));
        let expected = if before || explicit {
            own
        } else {
            credentials(0, (65534, 65534))
        };
        assert_eq!(m.vm.read(p + 80, 12).unwrap(), expected);
        assert_eq!(m.vm.word(p + 112), Ok(7));
        assert!(!m.fds[&7].cloexec);
    }
}
