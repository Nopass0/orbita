//! Private user namespace credentials and their single local consumer.
use super::*;

const NEXT: u64 = NEWPID | SIGCHLD;
const ADMIN: u64 = 1 << 21;
const BOTH: u64 = ADMIN | (ADMIN << 32);
const V3: u64 = 0x20080522;

fn map(m: &mut Machine<'_>, p: u64, leaf: &str, line: &str) {
    let fd = open(m, p, &format!("/proc/self/{leaf}"), 1).unwrap();
    m.vm.write(p, line.as_bytes()).unwrap();
    let n = line.len() as u64;
    assert_eq!(call(m, 1, [fd, p, n, 0, 0, 0]), Ok(n));
    assert_eq!(call(m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
}
fn mapped(m: &mut Machine<'_>, p: u64) {
    map(m, p, "setgroups", "deny");
    map(m, p, "gid_map", "1000 1000 1");
    map(m, p, "uid_map", "1000 1000 1");
}
fn read(m: &mut Machine<'_>, p: u64, tid: u64) -> u64 {
    m.vm.put(p, V3 | (tid << 32)).unwrap();
    m.vm.write(p + 64, &[255; 24]).unwrap();
    assert_eq!(call(m, 125, [p, p + 64, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(p + 72, 16).unwrap(), [0; 16]);
    m.vm.word(p + 64).unwrap()
}
fn set(m: &mut Machine<'_>, p: u64, request: u64) -> Result<u64> {
    m.vm.put(p, V3)?;
    m.vm.put(p + 64, request)?;
    m.vm.write(p + 72, &[0; 16])?;
    call(m, 126, [p, p + 64, 0, 0, 0, 0])
}
fn enter(m: &mut Machine<'_>, r: &mut Registers, p: u64) -> u64 {
    let raw = spawn(m, r, FLAGS);
    mapped(m, p);
    assert_eq!(read(m, p, 0), 0);
    assert_eq!(set(m, p, BOTH), Err(1));
    let before = m.family.userns().inode();
    assert_eq!(call(m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
    assert_ne!(m.family.userns().inode(), before);
    assert_eq!(read(m, p, 0), 0);
    assert_eq!(call(m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
    map(m, p, "setgroups", "deny");
    map(m, p, "gid_map", "1000 1000 1");
    assert_eq!(read(m, p, 0), 0);
    map(m, p, "uid_map", "1000 1000 1");
    assert_eq!(read(m, p, 0), BOTH);
    raw
}
fn status(m: &mut Machine<'_>, p: u64, path: &str) -> String {
    let fd = open(m, p, path, 0).unwrap();
    let n = call(m, 0, [fd, p + 1024, 1200, 0, 0, 0]).unwrap();
    assert_eq!(call(m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    String::from_utf8(m.vm.read(p + 1024, n as usize).unwrap()).unwrap()
}

#[test]
fn only_the_mapped_new_domain_can_retain_or_drop_its_existing_bit() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    let report = status(&mut m, p, "/proc/thread-self/status");
    assert!(report.contains("CapEff:\t0000000000200000\n"));
    assert!(report.contains("CapPrm:\t0000000000200000\n"));
    for k in ["CapBnd", "CapInh", "CapAmb"] {
        assert!(report.contains(&format!("{k}:\t0000000000000000\n")));
    }
    assert_eq!(call(&mut m, 157, [23, 21, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 157, [47, 2, 21, 0, 0, 0]), Err(1));
    for version in [0x19980330, 0x20071026, V3] {
        m.vm.put(p, version).unwrap();
        m.vm.write(p + 64, &[0; 24]).unwrap();
        assert_eq!(call(&mut m, 125, [p, p + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 64), Ok(BOTH));
        assert_eq!(call(&mut m, 126, [p, p + 64, 0, 0, 0, 0]), Ok(0));
    }
    for forbidden in [
        ADMIN,
        BOTH | 1,
        BOTH | (1 << 50),
        1 << 18 | (1 << 50),
        u64::MAX,
    ] {
        assert_eq!(set(&mut m, p, forbidden), Err(1));
        assert_eq!(read(&mut m, p, 0), BOTH);
    }
    for index in 8..24 {
        m.vm.write(p + 64 + index, &[1]).unwrap();
        assert_eq!(call(&mut m, 126, [p, p + 64, 0, 0, 0, 0]), Err(1));
        assert_eq!(read(&mut m, p, 0), BOTH);
    }
    assert_eq!(set(&mut m, p, ADMIN << 32), Ok(0));
    assert_eq!(read(&mut m, p, 0), ADMIN << 32);
    assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
    assert_eq!(set(&mut m, p, BOTH), Ok(0));
    assert_eq!(set(&mut m, p, 0), Ok(0));
    assert_eq!(set(&mut m, p, BOTH), Err(1));
    assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
    assert_eq!(read(&mut m, p, 0), 0);
    assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
    mapped(&mut m, p);
    assert_eq!(read(&mut m, p, 0), 0);
    exit(&mut m, &mut r, 22);
    assert_eq!(call(&mut m, 61, [init, p, 0, 0, 0, 0]), Ok(init));
    assert_eq!(read(&mut m, p, 0), 0);
    assert_eq!(set(&mut m, p, BOTH), Err(1));
}

#[test]
fn scoped_namespace_creation_never_changes_acl_or_other_policies() {
    let mut fs = Store::new();
    fs.insert("/tmp/restricted", b"test".to_vec());
    fs.modes.insert("/tmp/restricted".into(), 0);
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    enter(&mut m, &mut r, p);
    assert_eq!(open(&mut m, p, "/tmp/restricted", 0), Err(13));
    assert_eq!(open(&mut m, p, "/proc/self/status", 1), Err(13));
    assert_eq!(call(&mut m, 105, [0; 6]), Err(1));
    m.vm.write(p, b"/\0").unwrap();
    assert_eq!(call(&mut m, 161, [p, 0, 0, 0, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 272, [0x40000000, 0, 0, 0, 0, 0]), Err(22));
    assert!(call(&mut m, 165, [0; 6]).is_err());
    assert!(call(&mut m, 308, [0; 6]).is_err());
    assert_eq!(call(&mut m, 157, [24, 21, 0, 0, 0, 0]), Err(1));
    assert_eq!(call(&mut m, 56, [FLAGS, 0, 0, 0, 0, 0]), Err(22));
    for other in [0x100, 0x200, 0x4000, 0x10000, 0x4000_0000] {
        assert_eq!(call(&mut m, 56, [NEXT | other, 0, 0, 0, 0, 0]), Err(22));
    }
    assert_eq!(read(&mut m, p, 0), BOTH);
    assert_eq!(m.family.count(), 1);
}

#[test]
fn dropped_shared_or_foreign_domains_cannot_create_new_pid_levels() {
    for variant in [0, 2, 3, 4, 5] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        let init = spawn(
            &mut m,
            &mut r,
            if variant == 0 {
                NEWUSER | SIGCHLD
            } else {
                FLAGS
            },
        );
        mapped(&mut m, p);
        match variant {
            2 => {
                spawn(&mut m, &mut r, SIGCHLD);
            }
            3 | 4 => {
                spawn(&mut m, &mut r, if variant == 3 { SIGCHLD } else { 0x211 });
                switch(&mut m, &mut r, init);
            }
            _ => {}
        }
        assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
        if variant == 5 {
            assert_eq!(set(&mut m, p, 0), Ok(0));
        }
        mapped(&mut m, p);
        assert_eq!(read(&mut m, p, 0), 0, "variant {variant}");
        assert_eq!(set(&mut m, p, BOTH), Err(1));
        assert!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]).is_err());
    }
}

#[test]
fn no_new_privs_survives_unshare_and_exec_cannot_inherit_the_private_bit() {
    for before_maps in [false, true] {
        let mut fs = Store::new();
        fs.insert("/bin/app", sample());
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        spawn(&mut m, &mut r, FLAGS);
        mapped(&mut m, p);
        if !before_maps {
            assert_eq!(call(&mut m, 157, [38, 1, 0, 0, 0, 0]), Ok(0));
        }
        assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
        if before_maps {
            assert_eq!(call(&mut m, 157, [38, 1, 0, 0, 0, 0]), Ok(0));
        }
        assert_eq!(read(&mut m, p, 0), 0);
        mapped(&mut m, p);
        assert_eq!(call(&mut m, 157, [39, 0, 0, 0, 0, 0]), Ok(1));
        assert_eq!(read(&mut m, p, 0), BOTH);
        assert_eq!(set(&mut m, p, BOTH | 1), Err(1));
        m.vm.write(p, b"/bin/app\0").unwrap();
        assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
        let next = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(call(&mut m, 157, [39, 0, 0, 0, 0, 0]), Ok(1));
        assert_eq!(read(&mut m, next, 0), 0);
        assert_eq!(set(&mut m, next, BOTH), Err(1));
        assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
    }
}

#[test]
fn thread_local_drops_and_exec_do_not_regrant_or_cross_task_boundaries() {
    let mut fs = Store::new();
    fs.insert("/bin/app", sample());
    let mut broken = sample();
    broken[56] = 2;
    broken[120] = 3;
    broken[128..136].copy_from_slice(&240u64.to_le_bytes());
    broken[152..160].copy_from_slice(&8u64.to_le_bytes());
    broken[240..248].copy_from_slice(b"/no/ldx\0");
    fs.insert("/bin/broken", broken);
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    enter(&mut m, &mut r, p);
    let tid = m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(read(&mut m, p, tid), BOTH);
    assert_eq!(call(&mut m, 126, [p, p + 64, 0, 0, 0, 0]), Err(1));
    assert_eq!(set(&mut m, p, 0), Ok(0));
    assert_eq!(read(&mut m, p, tid), BOTH);
    for _ in 0..6 {
        m.rotate(&mut r, true).unwrap();
        if m.family.scope().first_level() && m.tid == tid {
            break;
        }
    }
    assert_eq!(m.tid, tid);
    assert_eq!(read(&mut m, p, 0), BOTH);
    assert_eq!(read(&mut m, p, 1), 0);
    let leader = status(&mut m, p, "/proc/self/status");
    assert!(leader.contains("CapEff:\t0000000000000000\n"));
    let me = status(&mut m, p, "/proc/thread-self/status");
    assert!(me.contains("CapEff:\t0000000000200000\n"));
    m.vm.write(p, b"/bin/broken\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Err(8));
    assert_eq!(read(&mut m, p, 0), BOTH);
    m.vm.write(p, b"/bin/app\0").unwrap();
    assert_eq!(m.execve(&mut r, p, 0, 0), Ok(0));
    let next = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(read(&mut m, next, 0), 0);
    assert_eq!(set(&mut m, next, BOTH), Err(1));
    assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
}

#[test]
fn both_clone_interfaces_create_real_private_descendants_with_parent_relative_wait() {
    for clone3 in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        let init = enter(&mut m, &mut r, p);
        let outer = m.family.actor();
        let scope = m.family.scope();
        let parent_ns = m.family.userns().inode();
        let child = if clone3 {
            m.vm.write(p, &[0; 88]).unwrap();
            m.vm.put(p, NEWPID).unwrap();
            m.vm.put(p + 32, SIGCHLD).unwrap();
            let visible = call(&mut m, 435, [p, 88, 0, 0, 0, 0]).unwrap();
            r.rax = visible;
            m.rotate(&mut r, false).unwrap();
            visible
        } else {
            spawn(&mut m, &mut r, NEXT)
        };
        let raw = m.family.pid();
        let actor = m.family.actor();
        let nested = m.family.scope();
        assert_eq!(m.family.userns().inode(), parent_ns);
        assert_eq!(nested.init(), raw);
        assert_ne!(nested.inode(), scope.inode());
        assert_eq!(
            (m.tid, m.family.local_pid(), m.family.local_parent()),
            (1, 1, 0)
        );
        assert_eq!(nested.visible(outer), 0);
        assert_eq!(scope.visible(actor), child);
        assert_eq!(Scope::ROOT.visible(actor), raw);
        assert_eq!(read(&mut m, p, 0), 0);
        assert_eq!(set(&mut m, p, BOTH), Err(1));
        assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(1));
        assert_eq!(call(&mut m, 62, [child, 0, 0, 0, 0, 0]), Err(3));
        assert_eq!(m.family.process_count(), 1);
        switch(&mut m, &mut r, init);
        assert_eq!(m.family.process_count(), 2);
        assert_eq!(m.family.lock_owner(raw), child);
        assert_eq!(read(&mut m, p, 0), BOTH);
        let pidfd = call(&mut m, 434, [child, 0, 0, 0, 0, 0]).unwrap();
        switch(&mut m, &mut r, 1);
        assert_eq!(call(&mut m, 61, [raw, 0, 1, 0, 0, 0]), Err(10));
        assert_eq!(read(&mut m, p, 0), 0);
        switch(&mut m, &mut r, raw);
        exit(&mut m, &mut r, 45);
        switch(&mut m, &mut r, init);
        assert_eq!(
            call(&mut m, 247, [3, pidfd, p + 128, EXITED | KEEP, 0, 0]),
            Ok(0)
        );
        assert_eq!(m.vm.word(p + 144).unwrap() as u32, child as u32);
        assert_eq!(call(&mut m, 61, [child, p, 0, 0, 0, 0]), Ok(child));
        assert_eq!(m.vm.word(p).unwrap() as u32, 45 << 8);
        assert!(m.family.zombies.is_empty());
    }
}

#[test]
fn the_reaper_can_drop_independently_and_its_exit_retires_the_subtree() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    spawn(&mut m, &mut r, SIGCHLD);
    let worker = m.family.pid();
    switch(&mut m, &mut r, init);
    assert_eq!(set(&mut m, p, 0), Ok(0));
    switch(&mut m, &mut r, worker);
    assert_eq!(read(&mut m, p, 0), BOTH);
    spawn(&mut m, &mut r, NEXT);
    let nested = m.family.pid();
    let branch = m.family.scope();
    spawn(&mut m, &mut r, SIGCHLD);
    let nested_worker = m.family.actor();
    exit(&mut m, &mut r, 31);
    switch(&mut m, &mut r, worker);
    spawn(&mut m, &mut r, NEXT);
    let sibling = m.family.scope();
    assert_eq!(sibling.visible(nested_worker), 0);
    assert!(!sibling.sees(branch));
    assert!(!branch.sees(sibling));
    switch(&mut m, &mut r, nested);
    spawn(&mut m, &mut r, SIGCHLD);
    assert!(m.family.zombies.contains_key(&nested_worker.id()));
    switch(&mut m, &mut r, init);
    assert_eq!(read(&mut m, p, 0), 0);
    exit(&mut m, &mut r, 90);
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.family.count(), 0);
    assert_eq!(call(&mut m, 61, [init, p, 0, 0, 0, 0]), Ok(init));
    assert!(m.family.zombies.is_empty());
    assert!(m.family.pidfds.is_empty());
    assert_eq!(read(&mut m, p, 0), 0);
}

#[test]
fn a_pending_grant_never_activates_in_a_shared_domain() {
    for thread in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(16384, 4096, 3).unwrap();
        let init = spawn(&mut m, &mut r, FLAGS);
        mapped(&mut m, p);
        assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
        let peer = if thread {
            m.thread(&r, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap()
        } else {
            spawn(&mut m, &mut r, SIGCHLD);
            let child = m.family.pid();
            switch(&mut m, &mut r, init);
            child
        };
        mapped(&mut m, p);
        assert_eq!(read(&mut m, p, 0), 0);
        assert_eq!(set(&mut m, p, BOTH), Err(1));
        if thread {
            assert_eq!(read(&mut m, p, peer), 0);
        } else {
            switch(&mut m, &mut r, peer);
            assert_eq!(read(&mut m, p, 0), 0);
        }
        assert_eq!(set(&mut m, p, BOTH), Err(1));
    }
}

#[test]
fn a_shared_root_helper_cannot_retain_rights_and_private_workers_can_fork_after_narrowing() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    let proc = open(&mut m, p, "/proc", 65536).unwrap();
    let helper = call(&mut m, 56, [0x84311, p + 16384, 0, 0, p + 8192, 0]).unwrap();
    r.rax = helper;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(read(&mut m, p, 0), 0);
    assert_eq!(set(&mut m, p, BOTH), Err(1));
    m.vm.write(p, b"/proc/self/fdinfo/\0").unwrap();
    assert_eq!(call(&mut m, 161, [p, 0, 0, 0, 0, 0]), Ok(0));
    exit(&mut m, &mut r, 0);
    switch(&mut m, &mut r, init);
    assert_eq!(call(&mut m, 61, [helper, 0, 0, 0, 0, 0]), Ok(helper));
    m.vm.write(p, b"self/task/\0").unwrap();
    assert_eq!(call(&mut m, 262, [proc, p, p + 128, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 144), Ok(3));
    assert_eq!(set(&mut m, p, BOTH), Ok(0));
    assert_eq!(open(&mut m, p, "/etc/hosts", 0), Err(2));
    spawn(&mut m, &mut r, SIGCHLD);
    let worker = m.family.pid();
    switch(&mut m, &mut r, init);
    assert_eq!(set(&mut m, p, 0), Ok(0));
    switch(&mut m, &mut r, worker);
    assert_eq!(read(&mut m, p, 0), BOTH);
    spawn(&mut m, &mut r, NEXT);
    assert_eq!(m.family.local_pid(), 1);
    assert_eq!(m.family.local_parent(), 0);
    assert_eq!(read(&mut m, p, 0), 0);
    assert_eq!(set(&mut m, p, 0), Ok(0));
    assert_eq!(open(&mut m, p, "/etc/hosts", 0), Err(2));
    assert_eq!(open(&mut m, p, "/proc", 65536), Err(2));
    exit(&mut m, &mut r, 1);
    switch(&mut m, &mut r, worker);
    assert_eq!(open(&mut m, p, "/proc", 65536), Err(2));
    switch(&mut m, &mut r, 1);
    assert!(open(&mut m, p, "/etc/hosts", 0).is_ok());
}

#[test]
fn orphaned_pid_init_reparents_only_to_the_original_private_reaper() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    let worker = spawn(&mut m, &mut r, SIGCHLD);
    let worker_raw = m.family.pid();
    let nested = spawn(&mut m, &mut r, NEXT);
    let nested_raw = m.family.pid();
    switch(&mut m, &mut r, worker_raw);
    exit(&mut m, &mut r, 31);
    switch(&mut m, &mut r, nested_raw);
    assert_eq!(m.family.local_parent(), 0);
    assert_eq!(m.family.parent(), init);
    exit(&mut m, &mut r, 32);
    switch(&mut m, &mut r, 1);
    assert_eq!(call(&mut m, 61, [nested_raw, 0, 1, 0, 0, 0]), Err(10));
    switch(&mut m, &mut r, init);
    for id in [worker, nested] {
        assert_eq!(call(&mut m, 61, [id, p, 0, 0, 0, 0]), Ok(id));
    }
    assert!(m.family.zombies.is_empty());
}

#[test]
fn queued_credentials_are_translated_for_each_ancestor_and_hidden_from_siblings() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let q = p + 4096;
    assert_eq!(call(&mut m, 53, [1, 5, 0, q + 256, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(q + 256), Ok(3 | (4 << 32)));
    m.vm.put(q + 192, 1).unwrap();
    for fd in [3, 4] {
        assert_eq!(call(&mut m, 54, [fd, 1, 16, q + 192, 4, 0]), Ok(0));
    }
    for (offset, value) in [
        (16, q + 128),
        (24, 1),
        (32, q + 64),
        (40, 32),
        (128, q + 144),
        (136, 1),
    ] {
        m.vm.put(q + offset, value).unwrap();
    }
    m.vm.write(q + 144, b"M").unwrap();
    let init = enter(&mut m, &mut r, p);
    assert_eq!(call(&mut m, 1, [3, q + 144, 1, 0, 0, 0]), Ok(1));
    let nested = spawn(&mut m, &mut r, NEXT);
    let raw = m.family.pid();
    assert_ne!(nested, raw);
    m.vm.put(q + 192, 12).unwrap();
    assert_eq!(call(&mut m, 55, [4, 1, 17, q + 200, q + 192, 0]), Ok(0));
    assert_eq!(m.vm.word(q + 200), Ok(1000 << 32));
    assert_eq!(call(&mut m, 47, [4, q, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(q + 80), Ok(1000 << 32));
    for forged in [raw, nested] {
        m.vm.put(q + 80, forged | 1000 << 32).unwrap();
        assert_eq!(call(&mut m, 46, [4, q, 0, 0, 0, 0]), Err(1));
    }
    m.vm.put(q + 80, 1 | 1000 << 32).unwrap();
    for _ in 0..3 {
        assert_eq!(call(&mut m, 46, [4, q, 0, 0, 0, 0]), Ok(1));
    }
    exit(&mut m, &mut r, 0);
    switch(&mut m, &mut r, init);
    assert_eq!(m.wait4([nested, 0, 0, 0, 0, 0]), Ok(nested));
    assert_eq!(call(&mut m, 47, [3, q, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(q + 80), Ok(nested | 1000 << 32));
    spawn(&mut m, &mut r, NEXT);
    assert_eq!(call(&mut m, 47, [3, q, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(q + 80), Ok(1000 << 32));
    switch(&mut m, &mut r, init);
    exit(&mut m, &mut r, 0);
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.wait4([init, 0, 0, 0, 0, 0]), Ok(init));
    assert_eq!(call(&mut m, 47, [3, q, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(q + 80), Ok(raw | 1000 << 32));
    assert_eq!(read(&mut m, p, 0), 0);
}

#[test]
fn nested_init_signal_authority_and_sigchld_use_each_receivers_pid_scope() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    let child = spawn(&mut m, &mut r, NEXT);
    let raw = m.family.pid();
    m.vm.write(p, &[0; 128]).unwrap();
    m.vm.put(p + 128, 1 << 9).unwrap();
    assert_eq!(call(&mut m, 14, [0, p + 128, 0, 8, 0, 0]), Ok(0));
    m.vm.put(p, 0x4000).unwrap();
    assert_eq!(call(&mut m, 13, [10, p, 0, 8, 0, 0]), Ok(0));
    switch(&mut m, &mut r, 1);
    // The outer invocation is not the direct parent.
    assert_eq!(call(&mut m, 62, [raw, 9, 0, 0, 0, 0]), Err(3));
    switch(&mut m, &mut r, init);
    assert_eq!(call(&mut m, 62, [child, 15, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 62, [child, 10, 0, 0, 0, 0]), Ok(0));
    switch(&mut m, &mut r, raw);
    m.deliver(&mut r).unwrap();
    assert_eq!(m.exit, None);
    assert_eq!(call(&mut m, 128, [p + 128, p + 256, 0, 8, 0, 0]), Ok(10));
    assert_eq!(m.vm.word(p + 272).unwrap() as u32, 0);
    switch(&mut m, &mut r, init);
    assert_eq!(call(&mut m, 62, [child, 9, 0, 0, 0, 0]), Ok(0));
    switch(&mut m, &mut r, raw);
    m.deliver(&mut r).unwrap();
    assert_eq!(m.exit, Some(137));
    m.rotate(&mut r, false).unwrap();
    switch(&mut m, &mut r, init);
    m.vm.put(p + 128, 1 << 16).unwrap();
    assert_eq!(call(&mut m, 128, [p + 128, p + 256, 0, 8, 0, 0]), Ok(17));
    assert_eq!(m.vm.word(p + 272).unwrap() as u32, child as u32);
    assert_eq!(m.wait4([child, p, 0, 0, 0, 0]), Ok(child));
    assert_eq!(m.vm.word(p).unwrap() as u32, 9);
}

mod ipc;
