use super::*;

#[test]
fn reopening_an_unlinked_description_uses_the_live_inode_and_a_new_offset() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let original = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    let link = p + 64;
    let out = p + 512;
    m.vm.write(link, format!("/proc/self/fd/{original}\0").as_bytes())
        .unwrap();
    assert_eq!(m.files(0, [original, out, 5, 0, 0, 0]), Ok(5));
    assert_eq!(m.files(73, [original, 6, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    let fresh = m.files(2, [p, 0xc2, 0o600, 0, 0, 0]).unwrap();
    let read = m.files(2, [link, CLOEXEC, 0, 0, 0, 0]).unwrap();
    assert!(m.fd(read as i32).unwrap().cloexec);
    assert_eq!(m.files(73, [read, 6, 0, 0, 0, 0]), Err(11));
    assert_eq!(m.files(73, [fresh, 6, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [read, out, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(out, 10).unwrap(), b"from-shell");
    assert_eq!(m.files(8, [original, 0, 1, 0, 0, 0]), Ok(5));
    assert_eq!(m.files(5, [read, out, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(out + 16), Ok(0));
    let write = m.files(2, [link, 1025, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(1, [write, p + 15, 5, 0, 0, 0]), Ok(5));
    assert_eq!(m.files(0, [read, out, 10, 0, 0, 0]), Ok(5));
    assert_eq!(m.vm.read(out, 5).unwrap(), b"child");
    assert_eq!(m.files(17, [fresh, out, 10, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(3, [original, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(2, [link, 0, 0, 0, 0, 0]), Err(2));
    assert_eq!(m.files(73, [read, 6, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(17, [read, out, 15, 0, 0, 0]), Ok(15));
    assert_eq!(m.vm.read(out, 15).unwrap(), b"from-shellchild");
}

#[test]
fn proc_reopen_never_authorizes_directory_path_only_ungranted_or_revoked_access() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let rw = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    let read = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    let only = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
    let dir = m.files(2, [p + 5, 65536, 0, 0, 0, 0]).unwrap();
    let link = p + 64;
    let mut probe = |fd, flags| {
        m.vm.write(link, format!("/proc/self/fd/{fd}\0").as_bytes())
            .unwrap();
        m.files(2, [link, flags, 0, 0, 0, 0])
    };
    assert_eq!(probe(dir, 0), Err(13));
    assert_eq!(probe(only, 0), Err(13));
    assert_eq!(probe(read, 1), Err(13));
    assert_eq!(probe(read, 2), Err(13));
    for flags in [64, 513, 0x20_0000] {
        assert_eq!(probe(rw, flags), Err(13));
    }
    assert_eq!(probe(rw, 65536), Err(20));
    assert_eq!(probe(rw, 0x20000), Err(40));
    assert_eq!(m.files(91, [rw, 0o400, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(2, [link, 2, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(2, [link, 1, 0, 0, 0, 0]), Err(13));
    let fd = m.files(2, [link, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(91, [rw, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(2, [link, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(0, [fd, p + 512, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"from-shell");
    assert_eq!(m.mmap([0, 4096, 5, 2, fd, 0]), Err(1));
}

#[test]
fn empty_access_checks_the_retained_inode_and_cannot_use_replacement_permissions() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let old = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    let empty = p + 256;
    m.vm.write(empty, b"\0").unwrap();
    let read = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    let dir = m.files(2, [p + 5, 65536, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(439, [dir, empty, 1, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [read, empty, 2, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [old, empty, 1, 0x1000, 0, 0]), Err(13));
    assert_eq!(m.files(439, [old, empty, 6, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(21, [p, 0, 0, 0, 0, 0]), Err(2));
    assert_eq!(m.files(439, [old, empty, 0, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [read, empty, 2, 0x1000, 0, 0]), Err(13));
    assert_eq!(m.files(91, [old, 0o400, 0, 0, 0, 0]), Ok(0));
    let new = m.files(2, [p, 66, 0o600, 0, 0, 0]).unwrap();
    assert_eq!(m.files(439, [new, empty, 2, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [old, empty, 2, 0x1000, 0, 0]), Err(13));
    assert_eq!(m.files(439, [old, empty, 4, 0x1000, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [old, empty, 1, 0x1000, 0, 0]), Err(13));
    assert_eq!(m.files(3, [old, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(439, [old, empty, 0, 0x1000, 0, 0]), Err(9));
}
