//! A process must see every open descriptor, including outer directories,
//! while retaining no way to open a target or traverse those directories.
use super::*;

const LIST: u64 = 0x90000;

fn at(m: &mut Machine<'_>, p: u64, dir: u64, name: &str, flags: u64) -> Result<u64> {
    m.vm.write(p, format!("{name}\0").as_bytes())?;
    call(m, 257, [dir, p, flags, 0, 0, 0])
}

fn metadata(
    m: &mut Machine<'_>,
    p: u64,
    dir: u64,
    name: &str,
    flags: u64,
) -> Result<(u64, u64, u64)> {
    m.vm.write(p, format!("{name}\0").as_bytes())?;
    let out = p + 512;
    call(m, 262, [dir, p, out, flags, 0, 0])?;
    Ok((
        m.vm.word(out + 8)?,
        m.vm.word(out + 16)?,
        m.vm.word(out + 24)? & 0xffff,
    ))
}

fn entry(m: &mut Machine<'_>, p: u64, fd: u64) -> Result<Option<(String, u64)>> {
    let n = call(m, 217, [fd, p + 512, 32, 0, 0, 0])?;
    if n == 0 {
        return Ok(None);
    }
    let name = m.vm.string(p + 512 + 19)?;
    let kind = m.vm.read(p + 512 + 18, 1)?[0];
    assert_eq!(kind, if name.starts_with('.') { 4 } else { 10 });
    Ok(Some((name, m.vm.word(p + 512)?)))
}

fn retired(m: &mut Machine<'_>, r: &mut Registers, p: u64) -> (u64, u64, u64) {
    let init = mapped(m, r, p);
    let proc = open(m, p, "/proc", LIST).unwrap();
    let old = open(m, p, "/tmp", LIST).unwrap();
    let files = open(m, p, "/proc/self/fd", LIST).unwrap();
    let child = fork(m, r, p, SHARED);
    assert_eq!(narrow(m, p), Ok(0));
    // The original table remains private. A new self query sees
    // precisely this child's descriptors and cannot outlive its owner.
    let own = at(m, p, proc, "self/fd/", LIST).unwrap();
    assert_eq!(at(m, p, own, "0", LIST), Err(13));
    assert!(m.close_fd(own as i32));
    m.exit = Some(0);
    m.rotate(r, false).unwrap();
    turn(m, r, init);
    assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));
    assert!(m.family.root_owner().is_some());
    (proc, old, files)
}

#[test]
fn a_directory_cannot_hide_from_the_callers_own_fd_audit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, old, files) = retired(&mut m, &mut r, p);
    assert_eq!(entry(&mut m, p, files), Err(13));
    assert_eq!(call(&mut m, 3, [files, 0, 0, 0, 0, 0]), Ok(0));
    let pidfd = call(&mut m, 434, [1, 0, 0, 0, 0, 0]).unwrap();
    let timer = call(&mut m, 290, [0, 0, 0, 0, 0, 0]).unwrap();
    let list = at(&mut m, p, proc, "self/fd/", LIST).unwrap();
    assert_eq!(call(&mut m, 72, [list, 1, 0, 0, 0, 0]), Ok(1));
    let dot = entry(&mut m, p, list).unwrap().unwrap();
    assert_eq!(dot.0, ".");
    assert_eq!(entry(&mut m, p, list), Ok(Some(("..".into(), dot.1))));
    let mut directories = Vec::new();
    let mut observed = Vec::new();
    while let Some((name, inode)) = entry(&mut m, p, list).unwrap() {
        let fd = name.parse::<u64>().unwrap();
        observed.push(fd);
        let (link, _, mode) = metadata(&mut m, p, list, &name, 0x100).unwrap();
        assert_eq!(link, inode);
        assert_eq!(mode & 0o170000, 0o120000);
        let stat = metadata(&mut m, p, list, &name, 0).unwrap();
        assert_eq!(metadata(&mut m, p, fd, "", 4096), Ok(stat));
        if fd == pidfd {
            assert_eq!(stat.2, 0o700);
        }
        if fd == timer {
            assert_eq!(stat.2, 0o600);
        }
        if stat.2 & 0o170000 == 0o040000 {
            directories.push(fd);
        }
    }
    assert_eq!(
        observed,
        m.fds.keys().map(|&n| n as u64).collect::<Vec<_>>()
    );
    assert_eq!(directories, [proc, old, list]);
    assert_eq!(call(&mut m, 3, [old, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(metadata(&mut m, p, list, &old.to_string(), 0), Err(2));
    let fd = call(&mut m, 32, [0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(fd, old);
    assert_eq!(
        metadata(&mut m, p, list, &fd.to_string(), 0),
        metadata(&mut m, p, 0, "", 4096)
    );
}

#[test]
fn only_numeric_metadata_and_task_counts_survive_the_root_transition() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, old, _) = retired(&mut m, &mut r, p);
    let list = at(&mut m, p, proc, "self/fd", LIST).unwrap();
    assert_eq!(call(&mut m, 81, [list, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 0, [list, p, 32, 0, 0, 0]), Err(21));
    for name in [
        "self/fd/0",
        "self/fd/../task",
        "self/task/1",
        "self/status",
        "self/fdinfo/0",
        "../tmp",
        "self/./fd",
    ] {
        assert!(at(&mut m, p, proc, name, LIST).is_err(), "{name}");
        assert!(metadata(&mut m, p, proc, name, 0).is_err(), "{name}");
    }
    for name in [
        "0",
        "1",
        &old.to_string(),
        "..",
        "../",
        "00",
        "-1",
        "+1",
        "0/",
        "2/..",
        "0/sub",
        "/proc/self/fd/0",
    ] {
        assert!(at(&mut m, p, list, name, 0).is_err(), "{name}");
        assert!(
            call(&mut m, 267, [list, p, p + 512, 256, 0, 0]).is_err(),
            "{name}"
        );
        if name
            .parse::<u64>()
            .ok()
            .is_none_or(|n| n.to_string() != name)
        {
            assert!(metadata(&mut m, p, list, name, 0).is_err(), "{name}");
        }
    }
    for flags in [LIST | 1, LIST | 64, LIST | 512, LIST | 0x20_0000, 0] {
        assert!(at(&mut m, p, proc, "self/fd/", flags).is_err());
    }
    assert_eq!(at(&mut m, p, old, "self/fd/", LIST), Err(13));
    assert_eq!(at(&mut m, p, proc, "self/task/", LIST), Err(13));
    let links = |m: &mut Machine<'_>| metadata(m, p, proc, "self/task/", 0).unwrap().1;
    assert_eq!(links(&mut m), 3);
    m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(links(&mut m), 4);
    assert_eq!(open(&mut m, p, "/proc/self/task", LIST), Err(2));
}

#[test]
fn fd_list_cookies_track_numbers_after_close_and_are_private_per_process() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let dir = open(&mut m, p, "/proc/self/fd", LIST).unwrap();
    let alias = call(&mut m, 32, [dir, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 217, [dir, p, 20, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 217, [dir, 0, 32, 0, 0, 0]), Err(14));
    for expected in [".", "..", "0"] {
        assert_eq!(entry(&mut m, p, dir).unwrap().unwrap().0, expected);
    }
    assert_eq!(call(&mut m, 3, [0, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(entry(&mut m, p, alias).unwrap().unwrap().0, "1");
    for name in ["2", "3", "4"] {
        assert_eq!(entry(&mut m, p, dir).unwrap().unwrap().0, name);
        assert_eq!(
            metadata(&mut m, p, dir, name, 0),
            metadata(&mut m, p, CWD as u64, &format!("/proc/self/fd/{name}"), 0)
        );
    }
    assert_eq!(entry(&mut m, p, dir), Ok(None));
    fork(&mut m, &mut r, p, 17);
    assert_eq!(entry(&mut m, p, alias), Err(13));
    assert_eq!(metadata(&mut m, p, dir, "1", 0), Err(13));
    let own = open(&mut m, p, "/proc/self/fd", LIST).unwrap();
    assert_eq!(entry(&mut m, p, own).unwrap().unwrap().0, ".");
}

#[test]
fn an_old_listing_cannot_be_reused_or_passed_to_a_new_process() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, _, _) = retired(&mut m, &mut r, p);
    let list = at(&mut m, p, proc, "self/fd", LIST).unwrap();
    fork(&mut m, &mut r, p, 17);
    assert_eq!(entry(&mut m, p, list), Err(13));
    assert_eq!(metadata(&mut m, p, list, "0", 0), Err(13));
    let own = at(&mut m, p, proc, "self/fd", LIST).unwrap();
    assert_eq!(entry(&mut m, p, own).unwrap().unwrap().0, ".");
    assert_eq!(call(&mut m, 81, [own, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(metadata(&mut m, p, proc, "self/task", 0), Err(13));
    assert_eq!(open(&mut m, p, "/proc", LIST), Err(2));
}

#[test]
fn reopening_the_proc_dot_grants_only_the_current_thread_count() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, outer, _) = retired(&mut m, &mut r, p);
    let query = at(&mut m, p, proc, ".", LIST).unwrap();
    let again = at(&mut m, p, query, ".", LIST).unwrap();
    assert_ne!(proc, query);
    assert_ne!(again, query);
    assert_eq!(call(&mut m, 72, [query, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(call(&mut m, 3, [proc, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 3, [query, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(metadata(&mut m, p, again, "self/task/", 0).unwrap().1, 3);
    m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(metadata(&mut m, p, again, "self/task", 0).unwrap().1, 4);
    assert_eq!(entry(&mut m, p, again), Err(13));
    assert_eq!(call(&mut m, 81, [again, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(at(&mut m, p, outer, ".", LIST), Err(13));
    for name in ["self/fd", "self/fd/0", "self/task/1", "self/../task", "..", "self/status"] {
        assert!(at(&mut m, p, again, name, LIST).is_err(), "{name}");
        assert!(metadata(&mut m, p, again, name, 0).is_err(), "{name}");
    }
    for flags in [0, LIST | 1, LIST | 64, LIST | 512, LIST | 0x20_0000, LIST | 0x400] {
        assert!(at(&mut m, p, again, ".", flags).is_err());
    }
}

#[test]
fn inherited_proc_never_selects_the_parent_or_its_open_file_list() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, _, _) = retired(&mut m, &mut r, p);
    let old = at(&mut m, p, proc, ".", LIST).unwrap();
    fork(&mut m, &mut r, p, 17);
    assert_eq!(metadata(&mut m, p, old, "self/task", 0), Err(13));
    assert_eq!(at(&mut m, p, old, ".", LIST), Err(13));
    let new = at(&mut m, p, proc, ".", LIST).unwrap();
    assert_eq!(at(&mut m, p, new, "self/fd", LIST), Err(13));
    assert_eq!(metadata(&mut m, p, new, "self/task", 0).unwrap().1, 3);
    let own = at(&mut m, p, proc, "self/fd", LIST).unwrap();
    assert_eq!(entry(&mut m, p, own).unwrap().unwrap().0, ".");
    assert_eq!(call(&mut m, 81, [own, 0, 0, 0, 0, 0]), Err(13));
    m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(metadata(&mut m, p, new, "self/task", 0).unwrap().1, 4);
}

#[test]
fn a_reopened_list_sees_only_the_descriptors_left_in_this_child() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let (proc, outer, _) = retired(&mut m, &mut r, p);
    let parent = m.family.pid();
    let old = at(&mut m, p, proc, "self/fd", LIST).unwrap();
    fork(&mut m, &mut r, p, 17);
    let list = at(&mut m, p, proc, "self/fd/", LIST).unwrap();
    assert!(m.close_fd(outer as i32));
    let name = outer.to_string();
    assert_eq!(metadata(&mut m, p, list, &name, 0), Err(2));
    assert_eq!(metadata(&mut m, p, old, &name, 0), Err(13));
    while let Some((label, _)) = entry(&mut m, p, list).unwrap() {
        assert_ne!(label, name);
    }
    assert_eq!(at(&mut m, p, list, "0", 0), Err(13));
    assert_eq!(at(&mut m, p, proc, "../etc", LIST), Err(13));
    turn(&mut m, &mut r, parent);
    assert_eq!(metadata(&mut m, p, old, &name, 0).unwrap().2 & 0o170000, 0o040000);
}
