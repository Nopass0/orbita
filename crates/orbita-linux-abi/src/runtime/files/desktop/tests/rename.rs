use super::*;

const CWD: u64 = -100i64 as u64;
const FINAL: &str = "/home/user/seed";
const DRAFT: &str = "/home/user/moved";

#[test]
fn duplicate_and_queued_right_keep_the_previous_inode_after_replacement() {
    let mut fs = desktop();
    fs.create_file_path(DRAFT, b"new").unwrap();
    let source = fs.stat_path(DRAFT).unwrap().inode;
    let retired = fs.stat_path(FINAL).unwrap().inode;
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let target = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let dup = m.files(32, [target, 0, 0, 0, 0, 0]).unwrap();
        let queued = m.capture(dup as i32).unwrap();
        let previous = m.mmap([0, 4096, 3, 2, target, 0]).unwrap();
        let writer = m.files(2, [p + 9, 2, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(316, [CWD, p + 9, CWD, p, 1, 0]), Err(17));
        assert_eq!(m.files(316, [CWD, p + 9, CWD, p, 2, 0]), Err(22));
        assert_eq!(m.files(3, [target, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(73, [dup, 6, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(316, [CWD, p + 9, CWD, p, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [dup, p + 512, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 520), Ok(retired.0));
        assert_eq!(m.vm.word(p + 528), Ok(0));
        assert_eq!(m.files(3, [dup, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(73, [writer, 6, 0, 0, 0, 0]), Ok(0));
        let fresh = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(73, [fresh, 6, 0, 0, 0, 0]), Err(11));
        assert_eq!(m.files(5, [fresh, p + 512, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 520), Ok(source.0));
        assert_eq!(m.vm.word(p + 528), Ok(1));
        let transferred = m.install(queued, false).unwrap() as u64;
        assert_eq!(m.files(17, [transferred, p + 512, 10, 0, 0, 0]), Ok(10));
        assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"from-shell");
        assert_eq!(m.files(18, [transferred, p + 15, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(17, [transferred, p + 512, 10, 0, 0, 0]), Ok(10));
        assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"childshell");
        assert_eq!(m.files(3, [transferred, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(previous, 10).unwrap(), b"from-shell");
        assert_eq!(m.desktop_lookup(FINAL, 0).unwrap().inode, source);
        assert_eq!(m.fd(writer as i32).unwrap().current_path(), FINAL);
        assert_eq!(m.files(18, [writer, p + 15, 5, 3, 0, 0]), Ok(5));
        assert_eq!(m.vm.read(previous, 10).unwrap(), b"from-shell");
        assert!(!m.fs.has_file(FINAL));
        assert!(!m.fs.has_file(DRAFT));
    }
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"newchild");
    assert_eq!(fs.stat_path(DRAFT), Err(FsError::NotFound));
}

#[test]
fn target_watch_is_retired_and_source_watch_follows_a_single_directory_move() {
    let mut fs = desktop();
    fs.create_file_path(DRAFT, b"new").unwrap();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let fd = m.event_syscall(294, [0x800, 0, 0, 0, 0, 0]).unwrap();
    m.vm.write(p + 96, b"/home/user\0").unwrap();
    let parent = m.event_syscall(254, [fd, p + 96, 0x2c0, 0, 0, 0]).unwrap() as u32;
    let target = m.event_syscall(254, [fd, p, 0x400, 0, 0, 0]).unwrap() as u32;
    let source = m.event_syscall(254, [fd, p + 9, 0x802, 0, 0, 0]).unwrap() as u32;
    let out = p + 256;
    assert_eq!(m.files(316, [CWD, p + 9, CWD, p, 1, 0]), Err(17));
    assert_eq!(m.files(0, [fd, out, 256, 0, 0, 0]), Err(11));
    assert_eq!(m.files(82, [p + 9, p, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [fd, out, 256, 0, 0, 0]), Ok(112));
    let events = m.vm.read(out, 112).unwrap();
    let word = |at: usize| u32::from_le_bytes(events[at..at + 4].try_into().unwrap());
    for (at, watch, mask) in [
        (0, target, 0x400),
        (16, target, 0x8000),
        (32, parent, 0x40),
        (64, parent, 0x80),
        (96, source, 0x800),
    ] {
        assert_eq!((word(at), word(at + 4)), (watch, mask));
    }
    assert_ne!(word(40), 0);
    assert_eq!(word(40), word(72));
    assert_eq!(&events[48..54], b"moved\0");
    assert_eq!(&events[80..85], b"seed\0");
    assert_eq!(m.event_syscall(254, [fd, p, 2, 0, 0, 0]), Ok(source as u64));
    assert_eq!(
        m.event_syscall(255, [fd, target as u64, 0, 0, 0, 0]),
        Err(22)
    );
}

#[test]
fn denied_overwrite_never_touches_the_native_target_or_private_shadows() {
    let mut fs = desktop();
    fs.create_file_path(DRAFT, b"new").unwrap();
    fs.set_permissions_path(FINAL, orbita_fs::InodePermissions(0o444))
        .unwrap();
    let mut root = Store::new();
    root.insert(FINAL, vec![1]);
    root.insert(DRAFT, vec![2]);
    {
        let (mut m, p) = process(&mut root, &mut fs);
        assert_eq!(m.files(264, [CWD, p + 9, CWD, p, 0, 0]), Err(13));
        m.vm.write(p + 128, b"/home/user/.orbita-settings\0")
            .unwrap();
        assert_eq!(m.files(82, [p + 9, p + 128, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(82, [p + 9, p + 5, 0, 0, 0, 0]), Err(21));
    }
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"from-shell");
    assert_eq!(fs.read_file_path(DRAFT).unwrap(), b"new");
    assert_eq!(root.files[FINAL].as_slice(), &[1]);
    assert_eq!(root.files[DRAFT].as_slice(), &[2]);
}

#[test]
fn an_independent_machine_respects_a_transferred_description_between_ticks() {
    let mut fs = desktop();
    fs.create_file_path(DRAFT, b"new").unwrap();
    let mut root = Store::new();
    let held = {
        let (mut first, p) = process(&mut root, &mut fs);
        let fd = first.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        first.capture(fd as i32).unwrap()
    };
    let mut peer = Store::new();
    let (mut second, p) = process(&mut peer, &mut fs);
    assert!(!second.locks.is_open(FINAL));
    assert_eq!(second.files(264, [CWD, p + 9, CWD, p, 0, 0]), Ok(0));
    let incoming = second.install(held, false).unwrap() as u64;
    assert_eq!(second.files(17, [incoming, p + 256, 10, 0, 0, 0]), Ok(10));
    assert_eq!(second.vm.read(p + 256, 10).unwrap(), b"from-shell");
    assert_eq!(second.files(3, [incoming, 0, 0, 0, 0, 0]), Ok(0));
    drop(second);
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"new");
}

#[test]
fn a_windows_delete_veto_still_prevents_rename_or_unlink_by_a_native_command() {
    let mut fs = desktop();
    fs.create_file_path(DRAFT, b"new").unwrap();
    let veto = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open_description(FINAL, Access::READ, None, false, false, false)
        .unwrap()
        .deny_delete();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    assert_eq!(m.files(82, [p + 9, p, 0, 0, 0, 0]), Err(16));
    assert_eq!(m.files(82, [p, p + 9, 0, 0, 0, 0]), Err(16));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Err(16));
    drop(veto);
    assert_eq!(m.files(82, [p + 9, p, 0, 0, 0, 0]), Ok(0));
    drop(m);
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"new");
}
