use super::*;

fn shape(t: &mut Command, fd: u64) -> (u64, u64, u64) {
    assert_eq!(t.run(5, [fd, 512, 0, 0]), 0);
    (word(&t.mem.0[560..]), word(&t.mem.0[568..]), word(&t.mem.0[576..]))
}

#[test]
fn reserve_on_home_and_tmp_uses_the_exact_open_description() {
    let mut t = Command::new();
    t.mem.write(20, b"cache\0");
    t.mem.write(40, b"/tmp/cache\0");
    t.mem.write(64, b"abcde");
    let home = t.run(2, [20, 0x42, 0o600, 0]);
    let temp = t.run(2, [40, 0x42, 0o600, 0]);
    assert!(t.linux.desktop_call(285, home));
    assert!(!t.linux.desktop_call(285, temp));
    let other = t.run(32, [home, 0, 0, 0]);
    assert_eq!(t.run(1, [other, 64, 5, 0]), 5);
    assert_eq!(t.run(285, [home, 1, 1, 8192]), 0);
    assert_eq!(shape(&mut t, other), (5, 4096, 24));
    assert_eq!(t.run(4, [20, 256, 0, 0]), 0);
    assert_eq!(word(&t.mem.0[320..]), 24);
    assert_eq!(shape(&mut t, temp), (0, 4096, 0));
    assert_eq!(t.run(285, [temp, 0, 0, 33]), 0);
    assert_eq!(shape(&mut t, temp), (33, 4096, 8));
    assert_eq!(t.run(285, [home, 0, 0, 128]), 0);
    assert_eq!(t.run(8, [other, 0, 1, 0]), 5);
    assert_eq!(shape(&mut t, home), (128, 4096, 24));
    let file = t.fs.read_file_path("/home/user/work/cache").unwrap();
    assert_eq!(&file[..5], b"abcde");
    assert_eq!(&file[5..], &[0; 123]);
    assert_eq!(t.run(87, [20, 0, 0, 0]), 0);
    assert_eq!(t.run(285, [other, 1, 0, 16384]), 0);
    assert_eq!(shape(&mut t, home), (128, 4096, 32));
    let fresh = t.run(2, [20, 0x42, 0o600, 0]);
    assert_eq!(shape(&mut t, fresh), (0, 4096, 0));
    assert_eq!(t.run(77, [other, 1, 0, 0]), 0);
    assert_eq!(shape(&mut t, home), (1, 4096, 8));
}

#[test]
fn denied_ranges_and_read_only_descriptors_do_not_change_the_inode() {
    let mut t = Command::new();
    t.mem.write(20, b"cache\0");
    let fd = t.run(2, [20, 0x42, 0o600, 0]);
    let ro = t.run(2, [20, 0, 0, 0]);
    let path = t.run(2, [20, 0x200000, 0, 0]);
    let name = "/home/user/work/cache";
    let old = t.fs.stat_path(name).unwrap();
    for (args, errno) in [
        ([fd, 0, 0, 0], 22),
        ([fd, 0, u64::MAX, 1], 22),
        ([fd, 1, i64::MAX as u64, 1], 27),
        ([fd, 2, 0, 1], 95),
        ([fd, 1, 0, 1 << 24], 28),
        ([ro, 0, 0, 42], 9),
        ([path, 1, 0, 42], 9),
    ] {
        assert_eq!(t.run(285, args), (-i64::from(errno)) as u64, "{args:?}");
    }
    assert_eq!(t.fs.stat_path(name).unwrap(), old);
}
