use super::*;

const CWD: u64 = -100i64 as u64;
const NOW: u64 = (1 << 30) - 1;
const OMIT: u64 = NOW - 1;

fn pair(m: &mut Machine<'_>, at: u64, data: [u64; 4]) {
    for (i, n) in data.into_iter().enumerate() {
        m.vm.put(at + (8 * i) as u64, n).unwrap();
    }
}

#[test]
fn signed_dates_round_trip_in_stat_and_statx_and_outlive_the_program() {
    let mut fs = desktop();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        let t = p + 128;
        let at = p + 512;
        let stamp = [u64::MAX, 999_999_999, 1_720_001_234, 123_456_789];
        pair(&mut m, t, stamp);
        assert_eq!(m.files(90, [p, 0o400, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(280, [CWD, p, t, 0x100, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [fd, at, 0, 0, 0, 0]), Ok(0));
        for (off, n) in [72, 80, 88, 96].into_iter().zip(stamp) {
            assert_eq!(m.vm.word(at + off), Ok(n));
        }
        assert_eq!(m.files(332, [CWD, p, 0, 0x7ff, at, 0]), Ok(0));
        for (off, n) in [64, 72, 112, 120].into_iter().zip(stamp) {
            assert_eq!(m.vm.word(at + off), Ok(n));
        }
        assert!(!m.fs.times.contains_key("/home/user/seed"));
    }
    let meta = fs.stat_path("/home/user/seed").unwrap();
    assert_eq!(meta.times.accessed_ns, Some(-1));
    assert_eq!(meta.times.modified_ns, Some(1_720_001_234_123_456_789));
    assert_eq!(fs.read_file_path("/home/user/seed").unwrap(), b"from-shell");
}

#[test]
fn descriptor_updates_survive_rename_and_unlink_without_changing_a_replacement() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    let held = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
    let (t, at) = (p + 128, p + 512);
    pair(&mut m, t, [23, 24, 0, 0]);
    assert_eq!(m.files(132, [p, t, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(82, [p, p + 9, 0, 0, 0, 0]), Ok(0));
    pair(&mut m, t, [0, OMIT, 25, 54]);
    assert_eq!(m.files(280, [fd, 0, t, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(4, [p + 9, at, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(at + 72), Ok(23));
    assert_eq!(m.vm.word(at + 88), Ok(25));
    assert_eq!(m.vm.word(at + 96), Ok(54));
    assert_eq!(m.files(87, [p + 9, 0, 0, 0, 0, 0]), Ok(0));
    let other = m.files(2, [p + 9, 2 | 64, 0o600, 0, 0, 0]).unwrap();
    assert_eq!(m.files(5, [other, at, 0, 0, 0, 0]), Ok(0));
    let before = m.vm.word(at + 88).unwrap();
    pair(&mut m, t, [42, 567_891, 41, 17]);
    assert_eq!(m.files(261, [held, 0, t, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(5, [fd, at, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(at + 72), Ok(42));
    assert_eq!(m.vm.word(at + 80), Ok(567_891_000));
    assert_eq!(m.vm.word(at + 88), Ok(41));
    assert_eq!(m.vm.word(at + 96), Ok(17_000));
    assert_eq!(m.files(5, [other, at, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(at + 88), Ok(before));
}

#[test]
fn empty_path_bad_fractions_and_unrepresentable_values_are_atomic() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let fd = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
    let (t, at) = (p + 128, p + 512);
    pair(&mut m, t, [3, 123, 4, 456]);
    assert_eq!(m.files(280, [fd, 0, t, 0, 0, 0]), Err(9));
    assert_eq!(m.files(280, [fd, p + 4, t, 0, 0, 0]), Err(2));
    assert_eq!(m.files(280, [fd, p + 4, t, 0x1000, 0, 0]), Ok(0));
    pair(&mut m, t, [7, 0, 4, 1_000_000_000]);
    assert_eq!(m.files(280, [CWD, p, t, 0, 0, 0]), Err(22));
    assert_eq!(m.files(235, [p, t, 0, 0, 0, 0]), Err(22));
    pair(&mut m, t, [7, 0, i64::MAX as u64, 0]);
    assert_eq!(m.files(280, [CWD, p, t, 0, 0, 0]), Err(75));
    assert_eq!(m.files(280, [CWD, p, p + 4080, 0, 0, 0]), Err(14));
    pair(&mut m, t, [7, OMIT, 4, OMIT]);
    assert_eq!(m.files(280, [u64::MAX, 0, t, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(4, [p, at, 0, 0, 0, 0]), Ok(0));
    for (off, n) in [72, 80, 88, 96].into_iter().zip([3, 123, 4, 456]) {
        assert_eq!(m.vm.word(at + off), Ok(n));
    }
    pair(&mut m, t, [u64::MAX, NOW, u64::MAX, NOW]);
    assert_eq!(m.files(280, [CWD, p + 5, t, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(4, [p + 5, at, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(at + 72), m.vm.word(at + 88));
    assert_eq!(m.vm.word(at + 80), m.vm.word(at + 96));
}
