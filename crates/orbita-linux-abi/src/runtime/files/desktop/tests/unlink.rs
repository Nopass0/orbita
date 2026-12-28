use super::*;

const FILE: &str = "/home/user/seed";

#[test]
fn a_queued_descriptor_retains_the_unlinked_inode_without_retargeting_notifications() {
    let mut fs = desktop();
    let inode = fs.stat_path(FILE).unwrap().inode.0;
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let queued = m.capture(duplicate as i32).unwrap();
        let private = m.mmap([0, 4096, 3, 2, fd, 0]).unwrap();
        let a = p + 512;
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(3, [duplicate, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(2, [p, 0, 0, 0, 0, 0]), Err(2));
        assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Err(2));
        let fresh = m.files(2, [p, 0xc2, 0o600, 0, 0, 0]).unwrap();
        assert_eq!(m.files(5, [fresh, a, 0, 0, 0, 0]), Ok(0));
        assert_ne!(m.vm.word(a + 8).unwrap(), inode);
        assert_eq!(m.vm.word(a + 16), Ok(1));
        let notify = m.event_syscall(294, [0x800, 0, 0, 0, 0, 0]).unwrap();
        m.event_syscall(254, [notify, p, 0xfff, 0, 0, 0]).unwrap();
        let old = m.install(queued, false).unwrap() as u64;
        assert_eq!(m.files(5, [old, a, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(a + 8), Ok(inode));
        assert_eq!(m.vm.word(a + 16), Ok(0));
        assert_eq!(m.files(262, [old, p + 4, a, 0x1000, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(a + 16), Ok(0));
        assert_eq!(m.files(332, [old, p + 4, 0x1000, 0x7ff, a, 0]), Ok(0));
        assert_eq!(m.vm.read(a + 16, 4).unwrap(), 0u32.to_le_bytes());
        assert_eq!(m.vm.word(a + 32), Ok(inode));
        assert_eq!(m.files(138, [old, a, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(a), Ok(0x4f52_4246));
        assert_eq!(m.files(8, [old, 0, 2, 0, 0, 0]), Ok(10));
        assert_eq!(m.files(1, [old, p + 15, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(77, [old, 16, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(77, [old, 1 << 24, 0, 0, 0, 0]), Err(28));
        assert_eq!(m.files(91, [old, 0o400, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(74, [old, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(75, [old, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(17, [old, a, 32, 0, 0, 0]), Ok(16));
        assert_eq!(m.vm.read(a, 16).unwrap(), b"from-shellchild\0");
        assert_eq!(m.vm.read(private, 10).unwrap(), b"from-shell");
        let current = m.mmap([0, 4096, 1, 2, old, 0]).unwrap();
        assert_eq!(m.vm.read(current, 16).unwrap(), b"from-shellchild\0");
        assert_eq!(m.mmap([0, 4096, 3, 1, old, 0]), Err(19));
        assert_eq!(m.mmap([0, 4096, 5, 2, old, 0]), Err(1));
        let info = m.fd_snapshot(old as i32).unwrap();
        let text = core::str::from_utf8(info.as_slice()).unwrap();
        assert!(text.contains(&format!("ino:\t{inode}\n")));
        m.vm.write(p + 64, format!("/proc/self/fd/{old}\0").as_bytes())
            .unwrap();
        let expected = format!("{FILE} (deleted)");
        assert_eq!(
            m.files(89, [p + 64, a, 128, 0, 0, 0]),
            Ok(expected.len() as u64)
        );
        assert_eq!(m.vm.read(a, expected.len()).unwrap(), expected.as_bytes());
        assert_eq!(m.files(4, [p + 64, a, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(a + 8), Ok(inode));
        assert_eq!(m.vm.word(a + 16), Ok(0));
        assert_eq!(m.files(3, [old, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(89, [p + 64, a, 128, 0, 0, 0]), Err(2));
        assert_eq!(m.vm.read(current, 16).unwrap(), b"from-shellchild\0");
        assert_eq!(m.files(0, [notify, a, 256, 0, 0, 0]), Err(11));
        assert_eq!(m.files(1, [fresh, p + 15, 5, 0, 0, 0]), Ok(5));
        assert!(m.files(0, [notify, a, 256, 0, 0, 0]).unwrap() >= 16);
        assert!(!m.fs.has_file(FILE));
    }
    assert_eq!(fs.read_file_path(FILE).unwrap(), b"child");
    assert_eq!(fs.stat_path(FILE).unwrap().permissions.0, 0o600);
}

#[test]
fn a_parked_process_cannot_bind_a_reused_name_to_a_deleted_advisory_lock() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let original = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(73, [original, 6, 0, 0, 0, 0]), Ok(0));
    let other = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(73, [other, 6, 0, 0, 0, 0]), Err(11));
    // A different process table removed the entry during its own turn.
    // No local unlink, inotify event or lock retirement reaches this caller.
    let home = m.desktop_files.as_mut().unwrap();
    home.unlink_file(FILE).unwrap();
    let fresh = m.files(2, [p, 0xc2, 0o600, 0, 0, 0]).unwrap();
    assert_eq!(m.files(73, [fresh, 6, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(73, [other, 6, 0, 0, 0, 0]), Err(11));
    assert_eq!(m.files(3, [original, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(73, [other, 6, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(17, [other, p + 512, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"from-shell");
}

#[test]
fn a_new_login_cannot_use_a_queued_descriptor_to_recover_old_bytes() {
    let mut fs = desktop();
    let mut root = Store::new();
    let held = {
        let (mut first, p) = process(&mut root, &mut fs);
        let old = first.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        assert_eq!(first.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
        first.capture(old as i32).unwrap()
    };
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    fs.create_file_path(FILE, b"current").unwrap();
    let (mut next, p) = process(&mut root, &mut fs);
    let fd = next.install(held, false).unwrap() as u64;
    let a = p + 512;
    for (nr, args) in [
        (5, [fd, a, 0, 0, 0, 0]),
        (17, [fd, a, 7, 0, 0, 0]),
        (18, [fd, p + 15, 5, 0, 0, 0]),
        (77, [fd, 0, 0, 0, 0, 0]),
        (91, [fd, 0o777, 0, 0, 0, 0]),
        (138, [fd, a, 0, 0, 0, 0]),
    ] {
        assert_eq!(next.files(nr, args), Err(9), "{nr}");
    }
    assert!(next.fd_snapshot(fd as i32).is_err());
    assert_eq!(next.mmap([0, 4096, 1, 2, fd, 0]), Err(9));
    next.vm
        .write(p + 64, format!("/proc/self/fd/{fd}\0").as_bytes())
        .unwrap();
    assert_eq!(next.files(89, [p + 64, a, 128, 0, 0, 0]), Err(9));
    drop(next);
    assert_eq!(fs.read_file_path(FILE).unwrap(), b"current");
}
