use super::*;

#[test]
fn reserve_native_space_without_moving_eof_or_the_shared_offset() {
    let mut fs = desktop();
    let snapshot = fs.file_version("/home/user/seed").unwrap();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let other = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let at = p + 512;
        let free = m.desktop_files.as_ref().unwrap().space().free_blocks;
        assert_eq!(m.files(8, [fd, 5, 0, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(285, [fd, 1, 13, 2048, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [other, at, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 48), Ok(10));
        assert_eq!(m.vm.word(at + 56), Ok(512));
        assert_eq!(m.vm.word(at + 64), Ok(5));
        assert_eq!(m.files(332, [u64::MAX - 99, p, 0, 0x7ff, at, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 40), Ok(10));
        assert_eq!(m.vm.word(at + 48), Ok(5));
        assert_eq!(m.files(138, [fd, at, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 24), Ok(free - 4));
        assert_eq!(m.files(17, [fd, at, 32, 10, 0, 0]), Ok(0));
        assert_eq!(m.files(1, [other, p + 15, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(285, [other, 0, 8, 1016, 0, 0]), Ok(0));
        assert_eq!(m.files(285, [fd, 0, 1, 1, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(10));
        assert_eq!(m.files(5, [fd, at, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 48), Ok(1024));
        assert_eq!(m.vm.word(at + 64), Ok(5));
        assert!(!m.fs.has_file("/home/user/seed"));
    }
    let visible = fs.read_file_path("/home/user/seed").unwrap();
    assert_eq!(visible.len(), 1024);
    assert_eq!(&visible[..10], b"from-child");
    assert!(visible[10..].iter().all(|b| *b == 0));
    assert_eq!(snapshot.as_slice(), b"from-shell");
}

#[test]
fn invalid_ranges_and_non_writable_native_handles_leave_the_old_inode_unchanged() {
    let mut fs = desktop();
    let old = fs.stat_path("/home/user/seed").unwrap();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let ro = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        for (file, mode, start, len, code) in [
            (ro, 0, 0, 48, 9),
            (fd, 2, 0, 64, 95),
            (fd, 0, u64::MAX, 32, 22),
            (fd, 0, 0, 0, 22),
            (fd, 0, 0, u64::MAX, 22),
            (fd, 1, i64::MAX as u64, 1, 27),
            (fd, 0, 0, 2 << 20, 28),
            (fd, 1, 0, 2 << 20, 28),
        ] {
            assert_eq!(m.files(285, [file, mode, start, len, 0, 0]), Err(code));
        }
    }
    assert_eq!(fs.stat_path("/home/user/seed").unwrap(), old);
    assert_eq!(fs.read_file_path("/home/user/seed").unwrap(), b"from-shell");
}

#[test]
fn allocation_after_unlink_is_charged_to_the_held_file_only() {
    let mut fs = desktop();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let at = p + 512;
        assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
        let fresh = m.files(2, [p, 2 | 64, 0o600, 0, 0, 0]).unwrap();
        let free = m.desktop_files.as_ref().unwrap().space().free_blocks;
        assert_eq!(m.files(285, [fd, 1, 0, 4096, 0, 0]), Ok(0));
        assert_eq!(m.files(285, [fd, 0, 512, 512, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [fd, at, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 48), Ok(1024));
        assert_eq!(m.vm.word(at + 64), Ok(8));
        assert_eq!(m.files(5, [fresh, at, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(at + 48), Ok(0));
        assert_eq!(m.vm.word(at + 64), Ok(0));
        assert_eq!(m.desktop_files.as_ref().unwrap().space().free_blocks, free - 7);
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.desktop_files.as_ref().unwrap().space().free_blocks, free + 1);
    }
    assert_eq!(fs.read_file_path("/home/user/seed").unwrap(), b"");
}
