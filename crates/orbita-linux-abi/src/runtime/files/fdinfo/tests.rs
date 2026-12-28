use super::*;
use crate::{runtime::Registers, store::Store};

fn open(m: &mut Machine<'_>, p: u64, path: &str, flags: u64) -> Result<u64> {
    m.vm.write(p, format!("{path}\0").as_bytes())?;
    m.files(2, [p, flags, 0o600, 0, 0, 0])
}

fn read(m: &mut Machine<'_>, fd: u64, p: u64) -> String {
    let n = m.files(0, [fd, p, 256, 0, 0, 0]).unwrap();
    String::from_utf8(m.vm.read(p, n as usize).unwrap()).unwrap()
}

fn stat(m: &mut Machine<'_>, fd: u64, p: u64) -> (u64, u64, u64) {
    m.files(5, [fd, p, 0, 0, 0, 0]).unwrap();
    (
        m.vm.word(p + 8).unwrap(),
        m.vm.word(p + 24).unwrap() & 0xffff,
        m.vm.word(p + 48).unwrap(),
    )
}

#[test]
fn descriptor_flags_are_private_while_status_and_file_position_are_shared() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let source = open(&mut m, p, "/tmp/data", 0x80042).unwrap();
    let duplicate = m.files(32, [source, 0, 0, 0, 0, 0]).unwrap();
    let inode = stat(&mut m, source, p).0;
    m.vm.write(p, b"data").unwrap();
    assert_eq!(m.files(1, [source, p, 4, 0, 0, 0]), Ok(4));
    let first = open(&mut m, p, &format!("{DIRECTORY}/{source}"), 0).unwrap();
    let copy = open(&mut m, p, &format!("{DIRECTORY}/{duplicate}"), 0).unwrap();
    m.files(8, [duplicate, 1, 0, 0, 0, 0]).unwrap();
    m.files(72, [duplicate, 4, 0x800, 0, 0, 0]).unwrap();
    let next = open(&mut m, p, &format!("/proc/1/fdinfo/{source}"), 0).unwrap();
    assert_eq!(
        read(&mut m, first, p),
        format!("pos:\t4\nflags:\t0{:o}\nino:\t{inode}\n", CLOEXEC | 2)
    );
    assert_eq!(
        read(&mut m, copy, p),
        format!("pos:\t4\nflags:\t02\nino:\t{inode}\n")
    );
    assert_eq!(
        read(&mut m, next, p),
        format!("pos:\t1\nflags:\t0{:o}\nino:\t{inode}\n", CLOEXEC | 0x802)
    );
    assert_eq!(m.files(8, [source, 0, 1, 0, 0, 0]), Ok(1));
}

#[test]
fn snapshot_survives_close_and_reuse_without_retaining_the_underlying_file() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = open(&mut m, p, "/proc/self/ns/pid", 0).unwrap();
    let inode = stat(&mut m, fd, p).0;
    let name = format!("{DIRECTORY}/{fd}");
    let old = open(&mut m, p, &name, 0).unwrap();
    let (original, mode, size) = stat(&mut m, old, p);
    assert_eq!((mode, size), (0o100400, 0));
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(open(&mut m, p, &name, 0), Err(2));
    assert_eq!(stat(&mut m, old, p), (original, mode, size));
    assert_eq!(open(&mut m, p, "/etc/hosts", 0), Ok(fd));
    let other = stat(&mut m, fd, p).0;
    assert_ne!(other, inode);
    let now = open(&mut m, p, &name, 0).unwrap();
    assert!(read(&mut m, old, p).ends_with(&format!("ino:\t{inode}\n")));
    assert!(read(&mut m, now, p).ends_with(&format!("ino:\t{other}\n")));
    assert!(!m.fs.files.contains_key(&name));
}

fn entries(m: &mut Machine<'_>, fd: u64, p: u64) -> Vec<(String, u64)> {
    assert_eq!(m.files(8, [fd, 0, 0, 0, 0, 0]), Ok(0));
    let mut out = Vec::new();
    loop {
        let len = m.files(217, [fd, p, 32, 0, 0, 0]).unwrap();
        if len == 0 {
            return out;
        }
        let record = m.vm.read(p, len as usize).unwrap();
        let tail = &record[19..];
        let name =
            String::from_utf8(tail[..tail.iter().position(|b| *b == 0).unwrap()].to_vec()).unwrap();
        if !name.starts_with('.') {
            assert_eq!(record[18], 8);
            out.push((name, m.vm.word(p).unwrap()));
        }
    }
}

#[test]
fn dirents_are_numeric_include_the_cursor_and_refresh_on_rewind() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let dir = open(&mut m, p, DIRECTORY, 65536).unwrap();
    assert_eq!(stat(&mut m, dir, p).1, 0o40500);
    let initial = entries(&mut m, dir, p);
    assert_eq!(initial.len(), 4);
    for (index, (name, ino)) in initial.iter().enumerate() {
        assert_eq!(*name, index.to_string());
        m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
        m.files(262, [dir, p, p + 512, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(p + 520), Ok(*ino));
        assert_eq!(m.vm.word(p + 536).unwrap() & 0xffff, 0o100400);
    }
    m.vm.write(p, b"0\0").unwrap();
    let fd = m.files(257, [dir, p, 0, 0, 0, 0]).unwrap();
    assert_eq!(entries(&mut m, dir, p).last().unwrap().0, fd.to_string());
    m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(entries(&mut m, dir, p), initial);
}

#[test]
fn reject_noncanonical_names_writes_and_directory_traversal_through_a_leaf() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for bad in ["+0", "00", "-1", "01", "3", "2147483648", "other"] {
        assert_eq!(open(&mut m, p, &format!("{DIRECTORY}/{bad}"), 0), Err(2));
    }
    for flags in [1, 2, 512, 0x200001] {
        assert_eq!(open(&mut m, p, "/proc/self/fdinfo/0", flags), Err(13));
    }
    assert_eq!(m.files(21, [p, 4, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(21, [p, 2, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(21, [p, 1, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(89, [p, p + 512, 128, 0, 0, 0]), Err(22));
    assert_eq!(open(&mut m, p, "/proc/self/fdinfo/0/", 0), Err(20));
    assert_eq!(open(&mut m, p, "/proc/self/fdinfo/0/fake", 0), Err(20));
    assert_eq!(open(&mut m, p, "/proc/self/fdinfo/99", 0x42), Err(13));
}

#[test]
fn an_inherited_directory_does_not_expose_its_owners_file_table() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let dir = open(&mut m, p, DIRECTORY, 65536).unwrap();
    let parent = entries(&mut m, dir, p);
    m.files(8, [dir, 0, 0, 0, 0, 0]).unwrap();
    let mut regs = Registers::default();
    regs.rax = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.files(217, [dir, p, 512, 0, 0, 0]), Err(2));
    assert_eq!(m.files(81, [dir, 0, 0, 0, 0, 0]), Err(2));
    m.vm.write(p, b"0\0").unwrap();
    assert_eq!(m.files(257, [dir, p, 0, 0, 0, 0]), Err(2));
    m.files(3, [0; 6]).unwrap();
    assert_eq!(open(&mut m, p, "/proc/self/fdinfo/0", 0), Err(2));
    assert_eq!(open(&mut m, p, "/proc/1/fdinfo/0", 0), Err(2));
    let own = open(&mut m, p, "/proc/2/fdinfo", 65536).unwrap();
    assert_eq!(own, 0);
    assert_eq!(entries(&mut m, own, p).len(), 4);
    m.exit = Some(0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(entries(&mut m, dir, p), parent);
}
