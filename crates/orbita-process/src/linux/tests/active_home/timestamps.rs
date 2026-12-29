use super::*;

const CWD: u64 = -100i64 as u64;
const NOW: u64 = (1 << 30) - 1;
const OMIT: u64 = NOW - 1;
const CLOCK: [u64; 2] = [1_710_123_456, 789_000_123];

fn input(t: &mut Command, pair: [u64; 4]) -> u64 {
    for (i, n) in pair.iter().enumerate() {
        assert!(t.mem.write(144 + 8 * i as u64, &n.to_le_bytes()));
    }
    144
}

fn stat(t: &mut Command, fd: u64) -> [[u64; 2]; 3] {
    assert_eq!(t.run(5, [fd, 512, 0, 0]), 0);
    core::array::from_fn(|i| core::array::from_fn(|j| word(&t.mem.0[584 + i * 16 + j * 8..])))
}

#[test]
fn native_times_are_identical_on_the_desktop_and_the_temporary_volume() {
    let mut t = Command::new();
    for path in [b"current\0".as_slice(), b"/tmp/private\0"] {
        t.mem.write(20, path);
        let fd = t.run(2, [20, 0x42, 0o600, 0]);
        assert!(fd < 100);
        let p = input(&mut t, [u64::MAX, 999_999_999, 0, 0]);
        assert_eq!(t.run(280, [CWD, 20, p, 0]), 0);
        assert_eq!(stat(&mut t, fd), [[u64::MAX, 999_999_999], [0, 0], CLOCK]);
        if path[0] != b'/' {
            let meta = t.fs.stat_path("/home/user/work/current").unwrap();
            assert_eq!(meta.times.accessed_ns, Some(-1));
            assert_eq!(meta.times.modified_ns, Some(0));
        }
        input(&mut t, [22, 1, 7, 999_999]);
        assert_eq!(t.run(235, [20, p, 0, 0]), 0);
        assert_eq!(stat(&mut t, fd), [[22, 1000], [7, 999_999_000], CLOCK]);
        input(&mut t, [9, 11, 0, 0]);
        assert_eq!(t.run(132, [20, p, 0, 0]), 0);
        assert_eq!(stat(&mut t, fd), [[9, 0], [11, 0], CLOCK]);
        input(&mut t, [0, OMIT, u64::MAX, NOW]);
        assert_eq!(t.run(280, [fd, 0, p, 0]), 0);
        assert_eq!(stat(&mut t, fd), [[9, 0], CLOCK, CLOCK]);
        assert_eq!(t.run(261, [fd, 0, 0, 0]), 0);
        assert_eq!(stat(&mut t, fd), [CLOCK; 3]);
        assert_eq!(t.run(3, [fd, 0, 0, 0]), 0);
    }
}

#[test]
fn descriptor_times_follow_the_old_inode_through_rename_unlink_and_replacement() {
    let mut t = Command::new();
    t.mem.write(20, b"saved\0");
    t.mem.write(40, b"moved\0");
    let fd = t.run(2, [20, 0x42, 0o600, 0]);
    let duplicate = t.run(32, [fd, 0, 0, 0]);
    let path = t.run(2, [20, 0x200000, 0, 0]);
    let p = input(&mut t, [10, 125, 12, 700]);
    assert_eq!(t.run(82, [20, 40, 0, 0]), 0);
    assert_eq!(t.run(280, [path, 0, p, 0]), -9i64 as u64);
    assert_eq!(t.run(280, [path, 96, p, 0x1000]), 0);
    assert_eq!(stat(&mut t, fd), [[10, 125], [12, 700], CLOCK]);
    assert_eq!(t.run(87, [40, 0, 0, 0]), 0);
    let fresh = t.run(2, [40, 0x42, 0o600, 0]);
    let before = stat(&mut t, fresh);
    input(&mut t, [5, 6, 7, 8]);
    assert_eq!(t.run(261, [duplicate, 0, p, 0]), 0);
    assert_eq!(stat(&mut t, fd), [[5, 6000], [7, 8000], CLOCK]);
    assert_eq!(stat(&mut t, fresh), before);
}

#[test]
fn invalid_inputs_are_atomic_and_double_omit_has_no_side_effect() {
    let mut t = Command::new();
    t.mem.write(20, b"check\0");
    t.mem.write(40, b"/proc/self/exe\0");
    let fd = t.run(2, [20, 0x42, 0o600, 0]);
    let before = stat(&mut t, fd);
    let p = input(&mut t, [9, 3, 6, 1_000_000_000]);
    assert_eq!(t.run(280, [fd, 0, p, 0]), -22i64 as u64);
    assert_eq!(t.run(235, [20, p, 0, 0]), -22i64 as u64);
    input(&mut t, [9, 3, i64::MAX as u64, 0]);
    assert_eq!(t.run(280, [CWD, 20, p, 0]), -75i64 as u64);
    assert_eq!(t.run(280, [CWD, 20, 4080, 0]), -14i64 as u64);
    assert_eq!(t.run(280, [fd, 0, u64::MAX, 0]), -14i64 as u64);
    assert_eq!(t.run(280, [CWD, 20, 0, 8]), -22i64 as u64);
    assert_eq!(t.run(280, [fd, 0, 0, 0x100]), -22i64 as u64);
    assert_eq!(t.run(280, [CWD, 0, 0, 0]), -14i64 as u64);
    assert_eq!(t.run(280, [fd, 96, 0, 0]), -2i64 as u64);
    assert_eq!(t.run(280, [CWD, 40, 0, 0]), -13i64 as u64);
    input(&mut t, [u64::MAX, OMIT, u64::MAX, OMIT]);
    assert_eq!(t.run(280, [999, u64::MAX, p, 0]), 0);
    assert_eq!(stat(&mut t, fd), before);
}
