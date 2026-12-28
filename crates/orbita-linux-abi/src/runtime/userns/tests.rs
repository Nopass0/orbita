//! Exercise the syscall dispatcher with real guest memory and process switches.
use super::*;
use crate::{image::tests::sample, runtime::Registers, store::Store};

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
}

fn spawn(m: &mut Machine<'_>, r: &mut Registers) -> u64 {
    let child = call(m, 56, [NEWUSER | 17, 0, 0, 0, 0, 0]).unwrap();
    assert!(m.family.userns().initial());
    r.rax = child;
    m.rotate(r, false).unwrap();
    assert_eq!((m.family.pid(), m.tid, r.rax), (child, child, 0));
    assert_eq!(m.family.userns().ids(), (OVERFLOW, OVERFLOW));
    child
}

fn open(m: &mut Machine<'_>, p: u64, name: &str, flags: u64) -> Result<u64> {
    m.vm.write(p, format!("{name}\0").as_bytes())?;
    call(m, 2, [p, flags, 0, 0, 0, 0])
}

fn write(m: &mut Machine<'_>, p: u64, fd: u64, data: &[u8]) -> Result<u64> {
    m.vm.write(p, data)?;
    call(m, 1, [fd, p, data.len() as u64, 0, 0, 0])
}

fn set(m: &mut Machine<'_>, p: u64, index: usize, data: &[u8]) -> Result<u64> {
    let fd = open(m, p, CONTROLS[index], 1 | 0x80000)?;
    let result = write(m, p, fd, data);
    m.close_fd(fd as i32);
    result
}

fn read(m: &mut Machine<'_>, p: u64, index: usize) -> Vec<u8> {
    let fd = open(m, p, CONTROLS[index], 0).unwrap();
    let n = call(m, 0, [fd, p, 128, 0, 0, 0]).unwrap();
    m.close_fd(fd as i32);
    m.vm.read(p, n as usize).unwrap()
}

fn check_caps(m: &mut Machine<'_>, p: u64) {
    m.vm.put(p, 0x2008_0522).unwrap();
    m.vm.write(p + 8, &[0xff; 24]).unwrap();
    assert_eq!(call(m, 125, [p, p + 8, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(p + 8, 24).unwrap(), [0; 24]);
}

#[test]
fn both_clone_forms_reject_unsupported_sharing_before_any_publication() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(p + 32, 17).unwrap();
    for other in [
        0x100,
        0x200,
        0x400,
        0x800,
        0x1000,
        0x4000,
        0x10f00,
        0x100000,
        0x20000,
        0x0200_0000,
        0x0400_0000,
        0x0800_0000,
        0x2000_0000 | 0x100,
        0x4000_0000,
        1 << 32,
    ] {
        let flags = NEWUSER | other;
        assert_eq!(call(&mut m, 56, [flags | 17, 0, p + 256, 0, 0, 0]), Err(22));
        m.vm.put(p, flags).unwrap();
        assert_eq!(call(&mut m, 435, [p, 88, 0, 0, 0, 0]), Err(22));
    }
    m.vm.put(p, NEWUSER).unwrap();
    m.vm.put(p + 32, 0).unwrap();
    assert_eq!(call(&mut m, 435, [p, 88, 0, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 56, [NEWUSER, 0, 0, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 56, [NEWUSER | 17, 8, 0, 0, 0, 0]), Err(14));
    m.limits[6].0 = 1;
    assert_eq!(call(&mut m, 56, [NEWUSER | 17, 0, 0, 0, 0, 0]), Err(11));
    assert_eq!(m.family.count(), 0);
    assert_eq!(m.fds.len(), 3);
    assert_eq!(m.vm.word(p + 256), Ok(0));
    assert!(m.family.userns().initial());
    m.limits[6].0 = 128;
    m.vm.put(p + 32, 17).unwrap();
    let child = call(&mut m, 435, [p, 88, 0, 0, 0, 0]).unwrap();
    assert_eq!(child, 2);
    let mut r = Registers::default();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.family.userns().ids(), (OVERFLOW, OVERFLOW));
    assert_eq!(call(&mut m, 435, [p, 88, 0, 0, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 56, [NEWUSER | 17, 0, 0, 0, 0, 0]), Err(1));
    assert_eq!(m.family.count(), 1);
}

#[test]
fn identity_translation_keeps_the_outside_owner_and_fast_replies_separate() {
    let mut fs = Store::new();
    fs.insert("/tmp/secret", vec![1]);
    fs.modes.insert("/tmp/secret".into(), 0o400);
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.clock_origin = Some(42);
    assert!(m.linux_labels().is_some());
    assert_eq!(call(&mut m, 157, [38, 1, 0, 0, 0, 0]), Ok(0));
    for path in CONTROLS {
        let denial = if path == CONTROLS[2] { 13 } else { 2 };
        assert_eq!(open(&mut m, p, path, 1), Err(denial));
    }
    m.vm.put(p, 42).unwrap();
    let child = spawn(&mut m, &mut r);
    assert!(m.linux_labels().is_none());
    assert_eq!(call(&mut m, 157, [39, 0, 0, 0, 0, 0]), Ok(1));
    for n in [102, 104, 107, 108] {
        assert_eq!(call(&mut m, n, [0; 6]), Ok(65534));
    }
    for n in [105, 106, 117, 119] {
        for v in [0, 1000, 65534] {
            assert_eq!(call(&mut m, n, [v, v, v, 0, 0, 0]), Err(1));
        }
    }
    assert_eq!(call(&mut m, 140, [2, 65534, 0, 0, 0, 0]), Err(3));
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    assert_eq!(set(&mut m, p, 1, b"27 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 0, b"0 0 1"), Err(1));
    assert_eq!(set(&mut m, p, 0, b"0 1000 1\n"), Ok(9));
    assert_eq!(m.family.userns().ids(), (0, OVERFLOW));
    assert_eq!(set(&mut m, p, 2, b"deny\n"), Ok(5));
    assert_eq!(set(&mut m, p, 2, b"allow"), Err(1));
    assert_eq!(set(&mut m, p, 1, b"27 1000 1"), Ok(9));
    assert_eq!(set(&mut m, p, 0, b"1 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 1, b"1 1000 1"), Err(1));
    assert_eq!(read(&mut m, p, 0), b"         0       1000          1\n");
    assert_eq!(read(&mut m, p, 1), b"        27       1000          1\n");
    assert_eq!(read(&mut m, p, 2), b"deny\n");
    assert_eq!(call(&mut m, 116, [0; 6]), Err(1));
    assert_eq!(call(&mut m, 115, [0; 6]), Ok(0));
    for (nr, expected) in [(102, 0), (104, 27), (107, 0), (108, 27)] {
        assert_eq!(call(&mut m, nr, [0; 6]), Ok(expected));
    }
    for (nr, expected) in [(118, 0u32), (120, 27)] {
        assert_eq!(call(&mut m, nr, [p, p + 4, p + 8, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p, 12).unwrap(), expected.to_le_bytes().repeat(3));
        let id = u64::from(expected);
        assert_eq!(call(&mut m, nr - 1, [id, u64::MAX, id, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, nr - 1, [1000, u64::MAX, id, 0, 0, 0]), Err(1));
    }
    check_caps(&mut m, p);
    assert_eq!(open(&mut m, p, "/tmp/secret", 1), Err(13));
    let fd = open(&mut m, p, "/tmp/secret", 0).unwrap();
    assert_eq!(call(&mut m, 5, [fd, p + 128, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 156), Ok(27 << 32));
    assert_eq!(call(&mut m, 332, [fd, 0, 0x1000, 0x7ff, p + 256, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 276), Ok(27 << 32));
    assert!(m.linux_labels().is_none());
    m.exit = Some(7);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.vm.word(p), Ok(42));
    assert!(m.linux_labels().is_some());
    assert_eq!(m.family.userns().ids(), (1000, 1000));
    assert_eq!(call(&mut m, 247, [1, child, p, 4, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 16), Ok(child | (1000u64 << 32)));
    for path in CONTROLS {
        let denial = if path == CONTROLS[2] { 13 } else { 2 };
        assert_eq!(open(&mut m, p, path, 1), Err(denial));
        assert!(!m.fs.files.contains_key(path));
    }
}

#[test]
fn malformed_discontiguous_or_faulting_maps_have_no_partial_effect() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    spawn(&mut m, &mut Registers::default());
    let fd = open(&mut m, p, CONTROLS[0], 2).unwrap();
    for bad in [
        "",
        "\n",
        "0",
        "0 1000",
        "0 1000 1 2",
        "0 1000 1\n\n",
        "0 1000 1\n1 1001 1",
        "0 1000 1\0",
        "0 1000 0",
        "0 1000 -1",
        "4294967295 1000 1",
        "4294967296 1000 1",
        "0 4294967295 1",
        "+1 1000 1",
        "1 -1 1",
        "1 1000 1X",
    ] {
        assert_eq!(write(&mut m, p, fd, bad.as_bytes()), Err(22), "{bad:?}");
    }
    for bad in ["0 0 1", "1000 1001 1", "1 1000 2"] {
        assert_eq!(write(&mut m, p, fd, bad.as_bytes()), Err(1), "{bad}");
    }
    assert_eq!(call(&mut m, 1, [fd, p, 4096, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 1, [fd, p + 4095, 8, 0, 0, 0]), Err(14));
    m.vm.write(p + 128, b"7 1000 1\n").unwrap();
    assert_eq!(call(&mut m, 18, [fd, p + 128, 9, 1, 0, 0]), Err(22));
    m.vm.put(p, p + 128).unwrap();
    m.vm.put(p + 8, 9).unwrap();
    m.vm.put(p + 16, p + 4096).unwrap();
    m.vm.put(p + 24, 9).unwrap();
    assert_eq!(call(&mut m, 20, [fd, p, 2, 0, 0, 0]), Err(14));
    m.vm.put(p + 16, p + 128).unwrap();
    assert_eq!(call(&mut m, 20, [fd, p, 2, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 8, [fd, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.family.userns().mapped(false), None);
    assert!(read(&mut m, p + 512, 0).is_empty());
    m.vm.put(p + 8, 3).unwrap();
    m.vm.put(p + 16, p + 131).unwrap();
    m.vm.put(p + 24, 6).unwrap();
    assert_eq!(call(&mut m, 20, [fd, p, 2, 0, 0, 0]), Ok(9));
    assert_eq!(m.family.userns().uid(), 7);
    assert_eq!(call(&mut m, 8, [fd, 0, 1, 0, 0, 0]), Ok(9));
    assert_eq!(call(&mut m, 18, [fd, p + 128, 9, 0, 0, 0]), Err(1));
    assert_eq!(set(&mut m, p, 2, b"deny\nallow"), Err(22));
    assert_eq!(set(&mut m, p, 2, b"allow"), Err(1));
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    assert_eq!(
        parse_map(b" 4294967294\t1000  1\n", OUTER),
        Ok(u32::MAX - 1)
    );
}

#[test]
fn proc_controls_are_pinned_nontransferable_and_do_not_open_the_overlay() {
    let mut fs = Store::new();
    fs.insert("/proc/self/cmdline", b"image\0".to_vec());
    fs.links.insert("/tmp/current".into(), "/proc/self".into());
    fs.links.insert("/tmp/map".into(), CONTROLS[0].into());
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(open(&mut m, p, "/tmp/map", 65), Err(13));
    spawn(&mut m, &mut r);
    let dir = open(&mut m, p, "/tmp/current", 65536).unwrap();
    let len = call(&mut m, 217, [dir, p, 1024, 0, 0, 0]).unwrap();
    let listing = m.vm.read(p, len as usize).unwrap();
    for path in CONTROLS {
        let name = path.rsplit('/').next().unwrap().as_bytes();
        assert!(listing.windows(name.len()).any(|w| w == name));
    }
    assert_eq!(open(&mut m, p, "/tmp/map", 0x20001), Err(40));
    for flags in [3, 0x20_0002, 0x401] {
        assert_eq!(open(&mut m, p, "/tmp/map", flags), Err(22));
    }
    assert_eq!(open(&mut m, p, "/tmp/map", 193), Err(17));
    assert_eq!(open(&mut m, p, "/tmp/current/cmdline", 513), Err(13));
    assert_eq!(open(&mut m, p, "/proc/1/uid_map", 1), Err(2));
    m.vm.write(p, b"uid_map\0").unwrap();
    let fd = call(&mut m, 257, [dir, p, 2, 0, 0, 0]).unwrap();
    let dup = call(&mut m, 32, [fd, 0, 0, 0, 0, 0]).unwrap();
    assert!(matches!(m.capture(fd as i32), Err(95)));
    assert_eq!(call(&mut m, 9, [0, 4096, 1, 2, fd, 0]), Err(19));
    assert_eq!(call(&mut m, 77, [fd, 0, 0, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 91, [fd, 0o777, 0, 0, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 285, [fd, 0, 0, 1, 0, 0]), Err(95));
    assert_eq!(call(&mut m, 5, [fd, p, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 24).unwrap() as u32, 0o100644);
    assert_eq!(m.vm.word(p + 48), Ok(0));
    assert_eq!(write(&mut m, p, dup, b"33 1000 1"), Ok(9));
    assert_eq!(call(&mut m, 8, [fd, 0, 1, 0, 0, 0]), Ok(9));
    assert_eq!(call(&mut m, 8, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 0, [dup, p, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p, 10).unwrap(), b"        33");
    let writer = open(&mut m, p, "/tmp/map", 1 | 64 | 512).unwrap();
    assert_eq!(write(&mut m, p, writer, b"0 1000 1"), Err(1));
    assert_eq!(m.family.userns().uid(), 33);
    assert!(!m.fs.files.contains_key(CONTROLS[0]));
    assert_eq!(
        m.fs.file("/proc/self/cmdline").unwrap().as_slice(),
        b"image\0"
    );
    let control = m.family.userns().control(CONTROLS[1]).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(control.read(&m.family), Err(1));
    assert_eq!(control.write(&m.family, 0, b"0 1000 1"), Err(1));
    assert_eq!(open(&mut m, p, "/tmp/map", 1), Err(2));
}

#[test]
fn descendant_cannot_initialize_parent_maps_but_observes_their_commit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let child = spawn(&mut m, &mut r);
    let fd = open(&mut m, p, CONTROLS[0], 2).unwrap();
    let grandchild = call(&mut m, 57, [0; 6]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), grandchild);
    assert_eq!(write(&mut m, p, fd, b"20 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 2, b"deny"), Err(1));
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(open(&mut m, p, CONTROLS[0], 2), Err(2));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(write(&mut m, p, fd, b"33 1000 1"), Ok(9));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    assert_eq!(set(&mut m, p, 1, b"34 1000 1"), Ok(9));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), grandchild);
    assert_eq!(m.family.userns().ids(), (33, 34));
    assert_eq!(call(&mut m, 140, [2, 33, 0, 0, 0, 0]), Ok(20));
    assert_eq!(call(&mut m, 140, [2, 1000, 0, 0, 0, 0]), Err(3));
    m.exit = Some(3);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(call(&mut m, 247, [1, grandchild, p, 4, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 16), Ok(grandchild | (33u64 << 32)));
    assert_eq!(m.vm.word(p + 24), Ok(3));
    m.vm.put(p, 1 << 16).unwrap();
    assert_eq!(call(&mut m, 128, [p, p + 128, 0, 8, 0, 0]), Ok(17));
    assert_eq!(m.vm.word(p + 144), Ok(grandchild | (33u64 << 32)));
}

#[test]
fn distinct_siblings_never_share_their_pending_or_committed_maps() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let first = spawn(&mut m, &mut r);
    assert_eq!(set(&mut m, p, 0, b"44 1000 1"), Ok(9));
    let first_gid = m.family.userns().control(CONTROLS[1]).unwrap();
    m.rotate(&mut r, true).unwrap();
    let second = spawn(&mut m, &mut r);
    assert_eq!(set(&mut m, p, 0, b"91 1000 1"), Ok(9));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    assert_eq!(first_gid.read(&m.family), Err(1));
    assert_eq!(first_gid.write(&m.family, 0, b"55 1000 1"), Err(1));
    assert_eq!(call(&mut m, 62, [first, 0, 0, 0, 0, 0]), Err(3));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), first);
    assert_eq!(m.family.userns().ids(), (44, OVERFLOW));
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.family.userns().ids(), (1000, 1000));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), second);
    assert_eq!(m.family.userns().ids(), (91, OVERFLOW));
    assert_eq!(read(&mut m, p, 2), b"deny\n");
}

#[test]
fn exec_preserves_the_namespace_and_freezes_any_missing_map() {
    let mut fs = Store::new();
    fs.insert("/bin/helper", sample());
    fs.modes.insert("/bin/helper".into(), 0o6755);
    fs.insert("/bin/bad", vec![0]);
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    spawn(&mut m, &mut r);
    // A native command runs while execve is still in flight. Its stdout
    // must not retain the previous image's map initialization authority.
    let output = open(&mut m, p, CONTROLS[0], 1).unwrap();
    assert_eq!(call(&mut m, 33, [output, 1, 0, 0, 0, 0]), Ok(1));
    m.vm.write(p, b"/bin/echo\0").unwrap();
    m.vm.write(p + 32, b"44 1000 1\0").unwrap();
    m.vm.put(p + 64, p).unwrap();
    m.vm.put(p + 72, p + 32).unwrap();
    m.vm.put(p + 80, 0).unwrap();
    assert_eq!(m.execve(&mut r, p, p + 64, 0), Err(1));
    assert_eq!(m.family.userns().mapped(false), None);
    m.vm.write(p, b"/bin/bad\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(8));
    assert_eq!(set(&mut m, p, 0, b"83 1000 1"), Ok(9));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    let fd = open(&mut m, p, CONTROLS[1], 1).unwrap();
    m.vm.write(p, b"/bin/helper\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(m.family.userns().ids(), (83, OVERFLOW));
    assert_eq!(write(&mut m, p, fd, b"25 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 1, b"25 1000 1"), Err(1));
    assert_eq!(read(&mut m, p, 2), b"deny\n");
    assert!(m.linux_labels().is_none());
    check_caps(&mut m, p);
    let aux = m.fs.file("/proc/self/auxv").unwrap();
    for (key, value) in [(11u64, 83u64), (12, 83), (13, 65534), (14, 65534)] {
        assert!(
            aux.chunks_exact(16)
                .any(|row| row[..8] == key.to_le_bytes() && row[8..] == value.to_le_bytes())
        );
    }
}

#[test]
fn peer_and_message_credentials_use_the_observers_view_only() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(call(&mut m, 53, [1, 5, 0, p + 256, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 256), Ok(3 | 4 << 32));
    m.vm.put(p + 192, 1).unwrap();
    assert_eq!(call(&mut m, 54, [4, 1, 16, p + 192, 4, 0]), Ok(0));
    for (offset, value) in [
        (16, p + 128),
        (24, 1),
        (32, p + 64),
        (40, 32),
        (64, 28),
        (72, 1 | 2 << 32),
        (128, p + 144),
        (136, 4),
    ] {
        m.vm.put(p + offset, value).unwrap();
    }
    let pid = spawn(&mut m, &mut r);
    for (uid, gid) in [(65534u64, 65534u64), (71, 72)] {
        if uid == 71 {
            assert_eq!(set(&mut m, p + 512, 0, b"71 1000 1"), Ok(9));
            assert_eq!(set(&mut m, p + 512, 2, b"deny"), Ok(4));
            assert_eq!(set(&mut m, p + 512, 1, b"72 1000 1"), Ok(9));
        }
        m.vm.put(p + 192, 12).unwrap();
        assert_eq!(call(&mut m, 55, [4, 1, 17, p + 200, p + 192, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 200), Ok(1 | uid << 32));
        assert_eq!(m.vm.word(p + 204), Ok(uid | gid << 32));
        m.vm.put(p + 80, pid).unwrap();
        m.vm.put(p + 84, uid | gid << 32).unwrap();
        let result = call(&mut m, 46, [3, p, 0, 0, 0, 0]);
        if uid == 65534 {
            assert_eq!(result, Err(1));
        } else {
            assert_eq!(result, Ok(4));
        }
    }
    // The outside identity cannot be injected as a local UID/GID.
    m.vm.put(p + 84, 1000 | (1000u64 << 32)).unwrap();
    assert_eq!(call(&mut m, 46, [3, p, 0, 0, 0, 0]), Err(1));
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(call(&mut m, 47, [4, p, 0, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.word(p + 80), Ok(pid | (1000u64 << 32)));
    assert_eq!(m.vm.word(p + 84), Ok(1000 | (1000u64 << 32)));
}

#[test]
fn threads_share_the_map_and_queued_signal_replies_translate_the_uid() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let pid = spawn(&mut m, &mut r);
    m.vm.put(p, 1 << 9).unwrap();
    assert_eq!(call(&mut m, 14, [0, p, 0, 8, 0, 0]), Ok(0));
    let thread = call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(set(&mut m, p + 256, 0, b"93 1000 1"), Ok(9));
    assert_eq!(call(&mut m, 128, [p, p + 64, 0, 8, 0, 0]), Ok(0));
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, thread);
    assert_eq!(call(&mut m, 102, [0; 6]), Ok(93));
    assert_eq!(call(&mut m, 234, [pid, pid, 10, 0, 0, 0]), Ok(0));
    m.exit_thread(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, pid);
    assert_eq!(r.rax, 10);
    assert_eq!(m.vm.word(p + 80), Ok(pid | (93u64 << 32)));
}

#[test]
fn unshare_uses_the_immediate_parent_and_does_not_retarget_open_maps() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut r = Registers::default();
    let detach = [NEWUSER, 0, 0, 0, 0, 0];
    m.clock_origin = Some(17);
    assert_eq!(call(&mut m, 272, [0; 6]), Ok(0));
    assert!(m.linux_labels().is_some());
    for bad in [NEWUSER | 17, NEWUSER | 0x4000_0000, 0x20000, u64::MAX] {
        assert_eq!(call(&mut m, 272, [bad, 0, 0, 0, 0, 0]), Err(22));
    }
    assert!(m.family.userns().initial());
    let pid = spawn(&mut m, &mut r);
    assert_eq!(call(&mut m, 272, detach), Err(1));
    assert_eq!(set(&mut m, p, 0, b"37 1000 1"), Ok(9));
    assert_eq!(call(&mut m, 272, detach), Err(1));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    assert_eq!(set(&mut m, p, 1, b"42 1000 1"), Ok(9));
    let stale = open(&mut m, p, CONTROLS[0], 2).unwrap();
    assert_eq!(call(&mut m, 272, detach), Ok(0));
    assert_eq!(m.family.pid(), pid);
    assert_eq!(m.family.userns().ids(), (OVERFLOW, OVERFLOW));
    assert_eq!(call(&mut m, 0, [stale, p, 32, 0, 0, 0]), Err(1));
    assert_eq!(write(&mut m, p, stale, b"51 37 1"), Err(1));
    assert_eq!(read(&mut m, p, 2), b"deny\n");
    assert_eq!(set(&mut m, p, 2, b"allow"), Err(1));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    assert_eq!(set(&mut m, p, 0, b"51 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 1, b"72 37 1"), Err(1));
    assert_eq!(set(&mut m, p, 0, b"51 37 1"), Ok(7));
    assert_eq!(set(&mut m, p, 1, b"72 42 1"), Ok(7));
    assert_eq!(read(&mut m, p, 0), b"        51         37          1\n");
    assert_eq!(read(&mut m, p, 1), b"        72         42          1\n");
    assert_eq!(m.family.userns().ids(), (51, 72));
    check_caps(&mut m, p);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.family.userns().ids(), (OUTER, OUTER));
    assert!(m.linux_labels().is_some());
}

#[test]
fn unshare_is_single_threaded_and_never_splits_a_vfork_pair() {
    for flags in [0x10f00, 0x4111] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let id = call(&mut m, 56, [flags, p + 8192, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Err(22));
        assert!(m.family.userns().initial());
        m.rotate(&mut Registers::default(), true).unwrap();
        assert_eq!(m.tid, id);
        assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Err(22));
        assert!(m.family.userns().initial());
    }
}

#[test]
fn nested_clone_and_unshare_stop_before_mutating_an_exhausted_namespace() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.clock_origin = Some(23);
    for depth in 1..=32 {
        if depth == 2 {
            let child = call(&mut m, 56, [NEWUSER | 17, 0, 0, 0, 0, 0]).unwrap();
            m.rotate(&mut Registers::default(), false).unwrap();
            assert_eq!(m.family.pid(), child);
        } else {
            assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
        }
        assert!(m.linux_labels().is_none());
        let outer = if depth == 1 { OUTER } else { depth - 1 };
        let record = format!("{depth} {outer} 1");
        let len = record.len() as u64;
        assert_eq!(set(&mut m, p, 0, record.as_bytes()), Ok(len));
        if depth == 1 {
            assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
        }
        assert_eq!(set(&mut m, p, 1, record.as_bytes()), Ok(len));
    }
    assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Err(28));
    assert_eq!(call(&mut m, 56, [NEWUSER | 17, 0, 0, 0, 0, 0]), Err(28));
    assert_eq!(m.family.count(), 1);
    assert_eq!(m.family.userns().ids(), (32, 32));
    assert_eq!(read(&mut m, p, 1), b"        32         31          1\n");
}

#[test]
fn namespace_handles_pin_the_open_identity_across_fork_unshare_and_fd_reuse() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let stat = p + 512;
    let target = p + 1024;
    for name in ["net", "mnt", "ipc", "uts"] {
        assert_eq!(open(&mut m, p, &format!("{DIRECTORY}/{name}"), 0), Err(2));
    }
    assert_eq!(open(&mut m, p, USER, 1), Err(13));
    assert_eq!(open(&mut m, p, USER, 2), Err(13));
    assert_eq!(open(&mut m, p, USER, 0x10000), Err(20));
    assert_eq!(open(&mut m, p, USER, 0x20000), Err(40));
    assert_eq!(call(&mut m, 21, [p, 4, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 21, [p, 2, 0, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 6, [p, stat, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(stat + 24).unwrap() & 0xffff, 0o120777);
    let link_ino = m.vm.word(stat + 8).unwrap();
    let dir = open(&mut m, p, DIRECTORY, 65536).unwrap();
    let len = call(&mut m, 217, [dir, stat, 256, 0, 0, 0]).unwrap();
    assert_eq!(len, 96);
    assert_eq!(m.vm.read(stat + 90, 5).unwrap(), b"\x0apid\0");
    assert_eq!(m.vm.word(stat + 48).unwrap(), link_ino);
    assert_eq!(m.vm.read(stat + 66, 6).unwrap(), b"\x0auser\0");
    m.vm.write(p, b"user\0").unwrap();
    let fd = call(&mut m, 257, [dir, p, 0, 0, 0, 0]).unwrap();
    let pinned = m.family.userns().clone();
    assert_ne!(pinned.inode(), link_ino);
    assert_eq!(call(&mut m, 0, [fd, p, 1, 0, 0, 0]), Err(22));
    assert_eq!(write(&mut m, p, fd, b"ab"), Err(9));
    assert!(matches!(m.capture(fd as i32), Err(95)));
    let duplicate = call(&mut m, 32, [fd, 0, 0, 0, 0, 0]).unwrap();
    let child = call(&mut m, 57, [0; 6]).unwrap();
    let mut r = Registers::default();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.family.userns().inode(), pinned.inode());
    assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
    let next = m.family.userns().clone();
    assert_ne!(next.inode(), pinned.inode());
    assert_eq!(call(&mut m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(open(&mut m, p, USER, 0x20_0000), Ok(fd));
    for (handle, expected) in [(fd, &next), (duplicate, &pinned)] {
        assert_eq!(call(&mut m, 5, [handle, stat, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(stat + 8).unwrap(), expected.inode());
        assert_eq!(m.vm.word(stat + 24).unwrap() & 0xffff, 0o100444);
        assert_eq!(
            call(&mut m, 332, [handle, 0, 0x1000, 0x7ff, stat, 0]),
            Ok(0)
        );
        assert_eq!(m.vm.word(stat + 32).unwrap(), expected.inode());
        m.vm.write(p, format!("/proc/self/fd/{handle}\0").as_bytes())
            .unwrap();
        let n = call(&mut m, 89, [p, target, 64, 0, 0, 0]).unwrap();
        assert_eq!(
            m.vm.read(target, n as usize).unwrap(),
            expected.target().as_bytes()
        );
    }
    m.vm.write(p, b"user\0").unwrap();
    m.vm.write(target, &[99; 64]).unwrap();
    assert_eq!(call(&mut m, 267, [dir, p, target, 5, 0, 0]), Ok(5));
    assert_eq!(m.vm.read(target, 6).unwrap(), b"user:c");
    assert_eq!(call(&mut m, 262, [dir, p, stat, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(stat + 8).unwrap(), next.inode());
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.family.userns().inode(), pinned.inode());
    assert!(!m.fs.files.contains_key(USER) && !m.fs.links.contains_key(USER));
}

#[test]
fn probe_group_policy_before_clone_and_lock_only_the_child() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let name = CONTROLS[2];
    let dir = open(&mut m, p, "/proc/self", 65536).unwrap();
    let n = call(&mut m, 217, [dir, p, 1024, 0, 0, 0]).unwrap();
    let listing = m.vm.read(p, n as usize).unwrap();
    assert!(listing.windows(10).any(|w| w == b"setgroups\0"));
    for path in &CONTROLS[..2] {
        let key = path.rsplit('/').next().unwrap().as_bytes();
        assert!(!listing.windows(key.len()).any(|w| w == key));
    }
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    let fd = open(&mut m, p, name, 0).unwrap();
    for mode in [0, 4] {
        assert_eq!(call(&mut m, 21, [p, mode, 0, 0, 0, 0]), Ok(0));
    }
    for mode in [1, 2, 6] {
        assert_eq!(call(&mut m, 21, [p, mode, 0, 0, 0, 0]), Err(13));
    }
    for flags in [1, 2, 65, 512, 513] {
        assert_eq!(open(&mut m, p, name, flags), Err(13));
    }
    assert_eq!(call(&mut m, 4, [p, p + 256, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 256 + 24).unwrap() as u32, 0o100444);
    assert_eq!(m.family.userns().control(name).unwrap().write(&m.family, 0, b"deny"), Err(1));
    assert_eq!(call(&mut m, 116, [0; 6]), Err(1));
    let mut r = Registers::default();
    spawn(&mut m, &mut r);
    assert_eq!(call(&mut m, 0, [fd, p, 128, 0, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 5, [fd, p, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 24).unwrap() as u32, 0o100444);
    assert_eq!(read(&mut m, p, 2), b"allow\n");
    assert_eq!(set(&mut m, p, 1, b"1000 1000 1"), Err(1));
    assert_eq!(set(&mut m, p, 2, b"deny"), Ok(4));
    assert_eq!(read(&mut m, p, 2), b"deny\n");
    assert_eq!(set(&mut m, p, 0, b"1000 1000 1"), Ok(11));
    assert_eq!(set(&mut m, p, 1, b"1000 1000 1"), Ok(11));
    check_caps(&mut m, p);
    assert_eq!(call(&mut m, 116, [0; 6]), Err(1));
    assert!(!m.fs.files.contains_key(name));
}
