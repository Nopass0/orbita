//! One-way narrowing at the guest syscall boundary.
use super::*;
use crate::{image::tests::sample, runtime::Registers, store::Store};

const USER: u64 = 0x1000_0000;
const PRIVATE: u64 = USER | 0x2000_0000 | 17;
const FS: u64 = 0x211;
const SHARED: u64 = 0x84311;

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
}

fn open(m: &mut Machine<'_>, p: u64, name: &str, flags: u64) -> Result<u64> {
    m.vm.write(p, format!("{name}\0").as_bytes())?;
    call(m, 2, [p, flags, 0o600, 0, 0, 0])
}

fn fork(m: &mut Machine<'_>, r: &mut Registers, p: u64, flags: u64) -> u64 {
    let stack = if flags == SHARED { p + 16384 } else { 0 };
    let tls = if flags == SHARED { p + 8192 } else { 0 };
    let pid = call(m, 56, [flags, stack, 0, 0, tls, 0]).unwrap();
    r.rax = pid;
    m.rotate(r, false).unwrap();
    assert_eq!(r.rax, 0);
    pid
}

fn turn(m: &mut Machine<'_>, r: &mut Registers, pid: u64) {
    for _ in 0..=m.family.count() {
        if m.family.pid() == pid {
            return;
        }
        m.rotate(r, true).unwrap();
    }
    panic!("blocked process {pid}");
}

fn mapped(m: &mut Machine<'_>, r: &mut Registers, p: u64) -> u64 {
    let init = fork(m, r, p, PRIVATE);
    for (name, data) in [
        ("uid_map", "1000 1000 1"),
        ("setgroups", "deny"),
        ("gid_map", "1000 1000 1"),
    ] {
        let fd = open(m, p, &format!("/proc/self/{name}"), 1).unwrap();
        m.vm.write(p, data.as_bytes()).unwrap();
        let size = data.len() as u64;
        assert_eq!(call(m, 1, [fd, p, size, 0, 0, 0]), Ok(size));
        assert_eq!(call(m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    }
    init
}

fn narrow(m: &mut Machine<'_>, p: u64) -> Result<u64> {
    m.vm.write(p, b"/proc/self/fdinfo/\0")?;
    call(m, 161, [p, 0, 0, 0, 0, 0])
}

fn empty_root(m: &mut Machine<'_>, p: u64) {
    assert_eq!(call(m, 79, [p, 512, 0, 0, 0, 0]), Ok(2));
    assert_eq!(m.vm.read(p, 2).unwrap(), b"/\0");
    let fd = open(m, p, "/", 65536).unwrap();
    assert_eq!(call(m, 217, [fd, p + 512, 512, 0, 0, 0]), Ok(48));
    assert_eq!(m.vm.word(p + 512), m.vm.word(p + 536));
    assert_eq!(call(m, 217, [fd, p + 512, 512, 0, 0, 0]), Ok(0));
    assert_eq!(open(m, p, "/0", 0), Err(2));
    assert_eq!(open(m, p, "/proc/self/fdinfo", 0), Err(2));
    assert_eq!(open(m, p, "/etc/hosts", 0), Err(2));
    assert_eq!(narrow(m, p), Err(1));
    assert_eq!(call(m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
}

#[test]
fn ordinary_callers_missing_maps_and_general_roots_get_no_authority() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    assert_eq!(narrow(&mut m, p), Err(1));
    fork(&mut m, &mut r, p, FS);
    assert_eq!(narrow(&mut m, p), Err(1));
    assert_eq!(m.cwd, "/home");
    turn(&mut m, &mut r, 1);
    fork(&mut m, &mut r, p, PRIVATE);
    fork(&mut m, &mut r, p, FS);
    assert_eq!(narrow(&mut m, p), Err(1));
    turn(&mut m, &mut r, 1);
    mapped(&mut m, &mut r, p);
    assert_eq!(narrow(&mut m, p), Err(1));
    fork(&mut m, &mut r, p, FS);
    for path in [
        "/",
        "/tmp",
        "/proc",
        "/proc/self/fd",
        "/proc/self/fdinfo/..",
    ] {
        m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
        assert_eq!(call(&mut m, 161, [p, 0, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.family.root_owner(), None);
        assert_eq!(m.cwd, "/home");
    }
    assert_eq!(call(&mut m, 161, [u64::MAX, 0, 0, 0, 0, 0]), Err(14));
    assert_eq!(m.family.root_owner(), None);
    assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
}

#[test]
fn active_owner_sees_real_fdinfo_and_vfork_parent_retains_only_the_retired_root() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = mapped(&mut m, &mut r, p);
    let child = fork(&mut m, &mut r, p, SHARED);
    let owner = m.family.pid();
    let dir = open(&mut m, p, fdinfo::DIRECTORY, 65536).unwrap();
    assert_eq!(call(&mut m, 5, [dir, p + 512, 0, 0, 0, 0]), Ok(0));
    let ino = m.vm.word(p + 520).unwrap();
    let before = open(&mut m, p, "/proc/self/fdinfo/0", 0).unwrap();
    let n = call(&mut m, 0, [before, p + 768, 256, 0, 0, 0]).unwrap();
    let actual = m.vm.read(p + 768, n as usize).unwrap();
    assert_eq!(narrow(&mut m, p), Ok(0));
    assert_eq!(m.family.root_owner(), Some(owner));
    let inside = open(&mut m, p, "/../.././0", 0).unwrap();
    assert_eq!(call(&mut m, 0, [inside, p + 768, 256, 0, 0, 0]), Ok(n));
    assert_eq!(m.vm.read(p + 768, n as usize).unwrap(), actual);
    assert_eq!(open(&mut m, p, "/0/..", 0), Err(20));
    assert_eq!(open(&mut m, p, "/tmp/../0", 0), Err(2));
    assert_eq!(open(&mut m, p, "/01", 0), Err(2));
    assert_eq!(open(&mut m, p, "/0", 1), Err(30));
    m.vm.write(p, b"/\0").unwrap();
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 4, [p, p + 512, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 520), Ok(ino));
    assert_eq!(m.vm.word(p + 536).unwrap() & 0xffff, 0o40500);
    assert_eq!(call(&mut m, 81, [dir, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.cwd, "/");
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    turn(&mut m, &mut r, init);
    assert_eq!(
        (m.family.pid(), r.rax, m.family.root_owner()),
        (init, child, Some(owner))
    );
    assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));
    empty_root(&mut m, p);
    // No ambient or scoped capability was granted, including bit 18.
    m.vm.put(p, 0x20080522).unwrap();
    m.vm.write(p + 64, &[255; 24]).unwrap();
    assert_eq!(call(&mut m, 125, [p, p + 64, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(p + 64, 24).unwrap(), vec![0; 24]);
    m.vm.put(p + 64, 1 << 18).unwrap();
    assert_eq!(call(&mut m, 126, [p, p + 64, 0, 0, 0, 0]), Err(1));
    fork(&mut m, &mut r, p, 17);
    empty_root(&mut m, p);
    assert_eq!(call(&mut m, 272, [USER, 0, 0, 0, 0, 0]), Ok(0));
    empty_root(&mut m, p);
    turn(&mut m, &mut r, 1);
    assert_eq!(m.family.root_owner(), None);
    assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
}

#[test]
fn every_path_route_and_inherited_directory_are_closed_after_narrowing() {
    let mut fs = Store::new();
    fs.insert("/bin/tool", sample());
    fs.insert("/tmp/script", b"#!/bin/tool\n".to_vec());
    fs.links.insert("/tmp/link".into(), "/etc/hosts".into());
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    mapped(&mut m, &mut r, p);
    let tmp = open(&mut m, p, "/tmp", 65536).unwrap();
    let proc = open(&mut m, p, "/proc", 65536).unwrap();
    let old_info = open(&mut m, p, fdinfo::DIRECTORY, 65536).unwrap();
    let watch = call(&mut m, 294, [0x800, 0, 0, 0, 0, 0]).unwrap();
    m.vm.write(p, b"/tmp\0").unwrap();
    assert!(call(&mut m, 254, [watch, p, 256, 0, 0, 0]).is_ok());
    open(&mut m, p, "/tmp/watched", 0x42).unwrap();
    fork(&mut m, &mut r, p, FS);
    assert_eq!(narrow(&mut m, p), Ok(0));
    for name in [
        "/proc",
        "/etc/hosts",
        "../../etc/hosts",
        "/tmp/link",
        "/tmp/script",
        "/proc/self/fd/0",
    ] {
        assert_eq!(open(&mut m, p, name, 0), Err(2));
        // File identities are never exported across a narrowed root.
        assert_eq!(call(&mut m, 303, [tmp, p, p + 512, p + 768, 0, 0]), Err(38));
        for nr in [4, 6, 21, 80, 89] {
            assert_eq!(
                call(&mut m, nr, [p, 0, 0, 0, 0, 0]),
                Err(2),
                "{name} nr={nr}"
            );
        }
        for nr in [257, 262, 267, 269, 332, 439] {
            assert_eq!(
                call(&mut m, nr, [CWD as u64, p, 0, 0, 0, 0]),
                Err(2),
                "{name} nr={nr}"
            );
        }
    }
    m.vm.write(p, b"existing\0").unwrap();
    for fd in [tmp, proc, old_info] {
        assert_eq!(call(&mut m, 81, [fd, 0, 0, 0, 0, 0]), Err(13));
        assert_eq!(call(&mut m, 217, [fd, p + 512, 512, 0, 0, 0]), Err(13));
        for nr in [257, 262, 267, 269, 332, 439] {
            assert_eq!(call(&mut m, nr, [fd, p, 0, 0, 0, 0]), Err(13), "nr={nr}");
        }
    }
    m.vm.write(p, b"/tmp/script\0").unwrap();
    for nr in [
        76, 82, 83, 84, 85, 86, 87, 88, 90, 91, 132, 235, 258, 261, 263, 264, 265, 266, 268, 280,
        316,
    ] {
        assert_eq!(call(&mut m, nr, [p, p, p, 0, 0, 0]), Err(30), "nr={nr}");
    }
    assert_eq!(call(&mut m, 254, [watch, p, 256, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 0, [watch, p + 512, 512, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 16, [watch, 0x541b, p + 512, 0, 0, 0]), Err(13));
    for path in ["/bin/tool", "/tmp/script", "/bin/sh", "/bin/echo"] {
        m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
        assert_eq!(call(&mut m, 59, [p, 0, 0, 0, 0, 0]), Err(13));
    }
    assert_eq!(m.native("pwd", &[], &[], 0).err(), Some(13));
    let sock = call(&mut m, 41, [1, 1, 0, 0, 0, 0]).unwrap();
    m.vm.write(p, b"\x01\0/tmp/socket\0").unwrap();
    for nr in [42, 49] {
        assert_eq!(call(&mut m, nr, [sock, p, 14, 0, 0, 0]), Err(13));
    }
    assert!(!m.domain.contains("/tmp/socket"));
    assert!(m.fs.has_file("/tmp/script"));
}

#[test]
fn publication_reaches_all_fs_peers_but_leaves_an_independent_fork_intact() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = mapped(&mut m, &mut r, p);
    fork(&mut m, &mut r, p, 17);
    let private = m.family.pid();
    turn(&mut m, &mut r, init);
    fork(&mut m, &mut r, p, FS);
    let peer = m.family.pid();
    turn(&mut m, &mut r, init);
    fork(&mut m, &mut r, p, FS);
    let owner = m.family.pid();
    assert_eq!(narrow(&mut m, p), Ok(0));
    for raw in [peer, init] {
        turn(&mut m, &mut r, raw);
        assert_eq!(m.family.root_owner(), Some(owner));
        assert_eq!(m.cwd, "/");
        assert_eq!(open(&mut m, p, "/0", 0), Err(2));
        assert_eq!(open(&mut m, p, "/etc/hosts", 0), Err(2));
    }
    turn(&mut m, &mut r, private);
    assert_eq!(m.family.root_owner(), None);
    assert_eq!(m.cwd, "/home");
    assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
    turn(&mut m, &mut r, owner);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    for raw in [init, peer] {
        turn(&mut m, &mut r, raw);
        empty_root(&mut m, p);
    }
}

#[test]
fn a_multithreaded_peer_or_an_outer_vm_peer_prevents_partial_narrowing() {
    for extra_vm in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        mapped(&mut m, &mut r, p);
        if extra_vm {
            fork(&mut m, &mut r, p, 0x4111);
        } else {
            m.thread(&r, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
        }
        let parent = m.family.pid();
        fork(&mut m, &mut r, p, SHARED);
        assert_eq!(narrow(&mut m, p), Err(1));
        assert_eq!(m.family.root_owner(), None);
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        turn(&mut m, &mut r, parent);
        assert_eq!(m.family.root_owner(), None);
        assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
    }
}

#[test]
fn unnamed_ipc_uses_existing_authority_after_the_tree_is_closed() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = mapped(&mut m, &mut r, p);
    call(&mut m, 53, [1, 5, 0, p + 512, 0, 0]).unwrap();
    let pair = m.vm.word(p + 512).unwrap();
    let left = pair & u32::MAX as u64;
    let right = pair >> 32;
    fork(&mut m, &mut r, p, SHARED);
    assert_eq!(narrow(&mut m, p), Ok(0));
    m.vm.write(p, b"ok").unwrap();
    assert_eq!(call(&mut m, 1, [left, p, 2, 0, 0, 0]), Ok(2));
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    turn(&mut m, &mut r, init);
    empty_root(&mut m, p);
    assert_eq!(call(&mut m, 0, [right, p + 256, 2, 0, 0, 0]), Ok(2));
    assert_eq!(m.vm.read(p + 256, 2).unwrap(), b"ok");
}

#[test]
fn no_fs_peer_can_keep_a_vm_shared_with_an_unrestricted_branch() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = mapped(&mut m, &mut r, p);
    fork(&mut m, &mut r, p, FS);
    fork(&mut m, &mut r, p, 0x4111);
    turn(&mut m, &mut r, init);
    fork(&mut m, &mut r, p, FS);
    assert_eq!(narrow(&mut m, p), Err(1));
    assert_eq!(m.family.root_owner(), None);
    turn(&mut m, &mut r, init);
    assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
}

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
#[test]
fn denied_lookups_record_only_fixed_labels_before_the_child_fault() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    mapped(&mut m, &mut r, p);
    let proc = open(&mut m, p, "/proc", 65536).unwrap();
    fork(&mut m, &mut r, p, FS);
    assert_eq!(narrow(&mut m, p), Ok(0));
    m.vm.write(p, b"/proc\0").unwrap();
    assert_eq!(call(&mut m, 262, [CWD as u64, p, p + 512, 0, 0, 0]), Err(2));
    m.vm.write(p, b"self/fd/\0").unwrap();
    assert_eq!(call(&mut m, 257, [proc, p, 0, 0, 0, 0]), Err(13));
    m.vm.write(p, b"/home/private-name\0").unwrap();
    assert_eq!(call(&mut m, 21, [p, 0, 0, 0, 0, 0]), Err(2));
    assert!(m.retire_faulted_child(&mut r).unwrap());
    assert_eq!(
        m.tail.child.unwrap().to_string(),
        "Metadata/Proc,Open/Files,Access/Other"
    );
}

mod fdlinks;
