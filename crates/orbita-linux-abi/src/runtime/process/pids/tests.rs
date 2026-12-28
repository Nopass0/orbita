//! Exercise both sides of each namespace boundary via guest syscalls.
use super::*;
use crate::{
    image::tests::sample,
    runtime::{Machine, Registers, Result},
    store::Store,
};

const FLAGS: u64 = NEWUSER | NEWPID | SIGCHLD;
const EXITED: u64 = 4;
const KEEP: u64 = 0x1000000;

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
}

fn open(m: &mut Machine<'_>, at: u64, path: &str, flags: u64) -> Result<u64> {
    m.vm.write(at, format!("{path}\0").as_bytes())?;
    call(m, 2, [at, flags, 0, 0, 0, 0])
}

fn spawn(m: &mut Machine<'_>, regs: &mut Registers, flags: u64) -> u64 {
    let child = call(m, 56, [flags, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = child;
    m.rotate(regs, false).unwrap();
    assert_eq!(regs.rax, 0);
    child
}

fn switch(m: &mut Machine<'_>, regs: &mut Registers, raw: u64) {
    for _ in 0..=m.family.count() {
        if m.family.pid() == raw {
            return;
        }
        m.rotate(regs, true).unwrap();
    }
    panic!("process {raw} never became runnable");
}

fn exit(m: &mut Machine<'_>, regs: &mut Registers, status: i32) {
    m.exit = Some(status);
    m.rotate(regs, false).unwrap();
}

#[test]
fn both_clone_forms_keep_the_outer_owner_and_pin_the_pid_namespace_fd() {
    for clone3 in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let stat = p + 512;
        let outer = open(&mut m, p, PID, 0).unwrap();
        assert_eq!(call(&mut m, 21, [p, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 21, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(open(&mut m, p, PID, 1), Err(13));
        assert_eq!(open(&mut m, p, PID, 0x20000), Err(40));
        assert_eq!(open(&mut m, p, PID, 0x10000), Err(20));
        assert!(matches!(m.capture(outer as i32), Err(95)));
        let mut regs = Registers::default();
        let raw = if clone3 {
            m.vm.put(p + 256, FLAGS & !255).unwrap();
            m.vm.put(p + 288, SIGCHLD).unwrap();
            let id = call(&mut m, 435, [p + 256, 88, 0, 0, 0, 0]).unwrap();
            regs.rax = id;
            m.rotate(&mut regs, false).unwrap();
            id
        } else {
            spawn(&mut m, &mut regs, FLAGS)
        };
        assert_eq!((raw, m.family.pid(), m.tid, regs.rax), (2, 2, 1, 0));
        assert_eq!(call(&mut m, 39, [0; 6]), Ok(1));
        assert_eq!(call(&mut m, 186, [0; 6]), Ok(1));
        assert_eq!(call(&mut m, 110, [0; 6]), Ok(0));
        assert_eq!(call(&mut m, 111, [0; 6]), Ok(0));
        assert_eq!(call(&mut m, 124, [0; 6]), Ok(0));
        assert_eq!(m.family.userns().ids(), (65534, 65534));
        assert_eq!(m.family.process_count(), 1);
        let scope = m.family.scope();
        let inner = open(&mut m, p, "/proc/1/ns/pid", 0).unwrap();
        assert_ne!(scope.inode(), Scope::ROOT.inode());
        assert_ne!(scope.inode(), m.family.userns().inode());
        for (fd, ns) in [(outer, Scope::ROOT), (inner, scope)] {
            assert_eq!(call(&mut m, 5, [fd, stat, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(stat + 8), Ok(ns.inode()));
            m.vm.write(p, format!("/proc/self/fd/{fd}\0").as_bytes())
                .unwrap();
            let len = call(&mut m, 89, [p, stat, 128, 0, 0, 0]).unwrap();
            assert_eq!(
                m.vm.read(stat, len as usize).unwrap(),
                ns.target().as_bytes()
            );
        }
        assert_eq!(open(&mut m, p, "/proc/2/status", 0), Err(2));
        let fd = open(&mut m, p, "/proc/self/status", 0).unwrap();
        let n = call(&mut m, 0, [fd, stat, 1024, 0, 0, 0]).unwrap();
        let text = String::from_utf8(m.vm.read(stat, n as usize).unwrap()).unwrap();
        assert!(text.contains("Tgid:\t1\nPid:\t1\nPPid:\t0\n"));
        assert!(text.contains("NStgid:\t1\nNSpid:\t1\n"));
        let dir = open(&mut m, p, "/proc", 65536).unwrap();
        m.vm.write(p, b"self/task/\0").unwrap();
        assert_eq!(call(&mut m, 262, [dir, p, stat, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(stat + 16), Ok(3));
        exit(&mut m, &mut regs, 27);
        assert_eq!((m.family.pid(), regs.rax), (1, raw));
        assert_eq!(m.family.scope(), Scope::ROOT);
        assert_eq!(call(&mut m, 61, [raw, p + 3000, 0, 0, 0, 0]), Ok(raw));
        assert_eq!(m.vm.word(p + 3000), Ok(27 << 8));
        assert!(m.family.zombies.is_empty());
    }
}

#[test]
fn reject_sharing_nesting_or_standalone_pid_creation_before_publication() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for flags in [
        NEWPID,
        NEWPID | SIGCHLD,
        FLAGS | 0x100,
        FLAGS | 0x10000,
        FLAGS | 0x40000000,
    ] {
        assert_eq!(call(&mut m, 56, [flags, 0, p, 0, 0, 0]), Err(22));
        assert_eq!(m.family.count(), 0);
    }
    assert_eq!(call(&mut m, 272, [NEWPID, 0, 0, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 56, [FLAGS, 8, 0, 0, 0, 0]), Err(14));
    assert_eq!(m.vm.word(p), Ok(0));
    let raw = spawn(&mut m, &mut regs, FLAGS);
    assert_eq!(raw, 2);
    assert_eq!(call(&mut m, 56, [FLAGS, 0, 0, 0, 0, 0]), Err(22));
    assert_eq!(m.family.count(), 1);
    assert_eq!(m.family.next, 2);
}

#[test]
fn different_namespaces_cannot_address_another_init_or_its_tasks() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let first = spawn(&mut m, &mut regs, FLAGS);
    let first_actor = m.family.actor();
    switch(&mut m, &mut regs, 1);
    let second = spawn(&mut m, &mut regs, FLAGS);
    let second_actor = m.family.actor();
    assert_eq!((first, second), (2, 3));
    assert_eq!(m.family.scope().visible(first_actor), 0);
    switch(&mut m, &mut regs, first);
    assert_eq!(m.family.scope().visible(second_actor), 0);
    // Candidate local 2 resolves to global 3, owned by the other namespace.
    for nr in [62, 121, 124, 145, 434] {
        assert_eq!(call(&mut m, nr, [2, 0, 0, 0, 0, 0]), Err(3));
    }
    assert_eq!(call(&mut m, 61, [2, 0, 1, 0, 0, 0]), Err(10));
    assert_eq!(call(&mut m, 140, [0, 2, 0, 0, 0, 0]), Err(3));
    assert_eq!(m.family.process_count(), 1);
    switch(&mut m, &mut regs, 1);
    assert_eq!(m.family.process_count(), 3);
    assert_eq!(m.family.scope().visible(first_actor), first);
    assert_eq!(m.family.scope().visible(second_actor), second);
    assert_eq!(call(&mut m, 145, [second, 0, 0, 0, 0, 0]), Ok(0));
}

#[test]
fn exec_keeps_pid_one_and_does_not_reopen_the_uid_map() {
    let mut fs = Store::new();
    fs.insert("/bin/helper", sample());
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let creator = spawn(&mut m, &mut regs, FLAGS);
    let scope = m.family.scope();
    let uid = open(&mut m, p, "/proc/self/uid_map", 1).unwrap();
    m.vm.write(p, b"42 1000 1").unwrap();
    assert_eq!(call(&mut m, 1, [uid, p, 9, 0, 0, 0]), Ok(9));
    let gid = open(&mut m, p, "/proc/self/gid_map", 1).unwrap();
    m.vm.write(p, b"/bin/helper\0").unwrap();
    assert_eq!(m.execve(&mut regs, p, 0, 0), Ok(0));
    assert_eq!(
        (m.family.pid(), m.tid, m.family.scope()),
        (creator, 1, scope)
    );
    assert_eq!(call(&mut m, 39, [0; 6]), Ok(1));
    assert_eq!(m.family.userns().ids(), (42, 65534));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"42 1000 1").unwrap();
    assert_eq!(call(&mut m, 1, [gid, p, 9, 0, 0, 0]), Err(1));
    assert!(m.linux_labels().is_none());
}

#[test]
fn child_pidfd_waitid_groups_and_wait4_are_relative_to_the_waiter() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let outer = call(&mut m, 434, [1, 0, 0, 0, 0, 0]).unwrap();
    let init = spawn(&mut m, &mut regs, FLAGS);
    assert_eq!(call(&mut m, 247, [3, outer, p, EXITED, 0, 0]), Err(10));
    assert_eq!(call(&mut m, 112, [0; 6]), Ok(1));
    assert_eq!(call(&mut m, 111, [0; 6]), Ok(1));
    let child = spawn(&mut m, &mut regs, SIGCHLD);
    assert_eq!((child, m.family.pid(), m.tid), (2, 3, 2));
    assert_eq!(call(&mut m, 110, [0; 6]), Ok(1));
    assert_eq!(call(&mut m, 39, [0; 6]), Ok(2));
    assert_eq!(call(&mut m, 124, [0; 6]), Ok(1));
    assert_eq!(call(&mut m, 109, [0; 6]), Ok(0));
    assert_eq!(call(&mut m, 111, [0; 6]), Ok(2));
    switch(&mut m, &mut regs, init);
    assert_eq!(call(&mut m, 121, [child, 0, 0, 0, 0, 0]), Ok(2));
    let fd = call(&mut m, 434, [child, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 434, [3, 0, 0, 0, 0, 0]), Err(3));
    assert_eq!(call(&mut m, 62, [child, 0, 0, 0, 0, 0]), Ok(0));
    switch(&mut m, &mut regs, 3);
    exit(&mut m, &mut regs, 41);
    switch(&mut m, &mut regs, init);
    for (kind, id) in [(1, child), (2, child), (3, fd)] {
        assert_eq!(call(&mut m, 247, [kind, id, p, EXITED | KEEP, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 16).unwrap() as u32, child as u32);
        assert_eq!(m.vm.word(p + 24), Ok(41));
    }
    assert_eq!(call(&mut m, 61, [3, p, 1, 0, 0, 0]), Err(10));
    assert_eq!(
        call(&mut m, 61, [child.wrapping_neg(), p, 0, 0, 0, 0]),
        Ok(child)
    );
    assert_eq!(m.vm.word(p).unwrap() as u32, 41 << 8);
    assert_eq!(call(&mut m, 247, [3, fd, p, EXITED, 0, 0]), Err(10));
    exit(&mut m, &mut regs, 9);
    assert_eq!(m.family.pid(), 1);
    assert_eq!(call(&mut m, 61, [init, p, 0, 0, 0, 0]), Ok(init));
    assert_eq!(m.vm.word(p).unwrap() as u32, 9 << 8);
}

#[test]
fn no_ancestor_can_wait_for_a_reparented_inner_descendant() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let init = spawn(&mut m, &mut regs, FLAGS);
    let parent = spawn(&mut m, &mut regs, SIGCHLD);
    let parent_raw = m.family.pid();
    let orphan = spawn(&mut m, &mut regs, SIGCHLD);
    let orphan_raw = m.family.pid();
    switch(&mut m, &mut regs, parent_raw);
    exit(&mut m, &mut regs, 31);
    switch(&mut m, &mut regs, orphan_raw);
    assert_eq!(call(&mut m, 110, [0; 6]), Ok(1));
    assert_eq!(m.family.parent(), init);
    exit(&mut m, &mut regs, 32);
    switch(&mut m, &mut regs, 1);
    assert_eq!(call(&mut m, 61, [orphan_raw, 0, 1, 0, 0, 0]), Err(10));
    switch(&mut m, &mut regs, init);
    for pid in [orphan, parent] {
        assert_eq!(call(&mut m, 61, [pid, 0, 1, 0, 0, 0]), Ok(pid));
    }
    assert!(m.family.zombies.is_empty());
}

#[test]
fn init_exit_reaps_its_parked_vfork_children_and_uncollected_zombies_only() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let outside = spawn(&mut m, &mut regs, SIGCHLD);
    switch(&mut m, &mut regs, 1);
    let init = spawn(&mut m, &mut regs, FLAGS);
    let finished = spawn(&mut m, &mut regs, SIGCHLD);
    exit(&mut m, &mut regs, 21);
    switch(&mut m, &mut regs, init);
    let fd = m.pidfd_open(finished, 0).unwrap();
    assert!(m.events.process(fd as i32).is_some());
    spawn(&mut m, &mut regs, SIGCHLD);
    let helper = m.family.pid();
    spawn(&mut m, &mut regs, 0x4111);
    let shared = m.family.pid();
    switch(&mut m, &mut regs, init);
    exit(&mut m, &mut regs, 22);
    switch(&mut m, &mut regs, 1);
    assert_eq!(m.family.count(), 1);
    assert!(m.family.pidfds.is_empty());
    assert_eq!(m.family.zombies.len(), 1);
    for lost in [helper, shared] {
        assert_eq!(m.wait4([lost, 0, 1, 0, 0, 0]), Err(10));
    }
    assert_eq!(m.wait4([init, 0, 0, 0, 0, 0]), Ok(init));
    switch(&mut m, &mut regs, outside);
    exit(&mut m, &mut regs, 23);
    assert_eq!(m.wait4([outside, 0, 0, 0, 0, 0]), Ok(outside));
    assert!(m.family.zombies.is_empty());
    assert_eq!(m.family.parked_memory().count(), 0);
}

#[test]
fn socket_credential_translation_uses_the_receiver_even_after_reap() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(call(&mut m, 53, [1, 5, 0, p + 256, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 256), Ok(3 | (4 << 32)));
    m.vm.put(p + 192, 1).unwrap();
    for fd in [3, 4] {
        assert_eq!(call(&mut m, 54, [fd, 1, 16, p + 192, 4, 0]), Ok(0));
    }
    m.vm.put(p + 16, p + 128).unwrap();
    m.vm.put(p + 24, 1).unwrap();
    m.vm.put(p + 32, p + 64).unwrap();
    m.vm.put(p + 40, 32).unwrap();
    m.vm.put(p + 128, p + 144).unwrap();
    m.vm.put(p + 136, 1).unwrap();
    m.vm.write(p + 144, b"O").unwrap();
    assert_eq!(call(&mut m, 1, [3, p + 144, 1, 0, 0, 0]), Ok(1));
    let init = spawn(&mut m, &mut regs, FLAGS);
    m.vm.put(p + 192, 12).unwrap();
    assert_eq!(call(&mut m, 55, [4, 1, 17, p + 200, p + 192, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 200), Ok(65534 << 32));
    assert_eq!(call(&mut m, 47, [4, p, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p + 80), Ok(65534 << 32));
    assert_eq!(m.vm.word(p + 72), Ok(1 | 2 << 32));
    for (name, record) in [
        ("uid_map", "37 1000 1"),
        ("setgroups", "deny"),
        ("gid_map", "42 1000 1"),
    ] {
        let fd = open(&mut m, p + 512, &format!("/proc/self/{name}"), 1).unwrap();
        m.vm.write(p + 512, record.as_bytes()).unwrap();
        let size = record.len() as u64;
        assert_eq!(call(&mut m, 1, [fd, p + 512, size, 0, 0, 0]), Ok(size));
    }
    // The sender must specify its own visible PID and IDs. Supplying
    // the parent's view of this child is not a valid credential.
    m.vm.put(p + 80, init | (37 << 32)).unwrap();
    m.vm.put(p + 88, 42).unwrap();
    assert_eq!(call(&mut m, 46, [4, p, 0, 0, 0, 0]), Err(1));
    m.vm.put(p + 80, 1 | (37 << 32)).unwrap();
    assert_eq!(call(&mut m, 46, [4, p, 0, 0, 0, 0]), Ok(1));
    assert_eq!(call(&mut m, 1, [4, p + 144, 1, 0, 0, 0]), Ok(1));
    exit(&mut m, &mut regs, 0);
    assert_eq!(m.wait4([init, 0, 0, 0, 0, 0]), Ok(init));
    for _ in 0..2 {
        assert_eq!(call(&mut m, 47, [3, p, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.vm.word(p + 80), Ok(init | 1000 << 32));
        assert_eq!(m.vm.word(p + 88).unwrap() as u32, 1000);
    }
}

#[test]
fn handled_signal_from_outside_has_zero_sender_and_sigchld_names_visible_child() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let init = spawn(&mut m, &mut regs, FLAGS);
    m.vm.put(p + 128, 1 << 9).unwrap();
    assert_eq!(call(&mut m, 14, [0, p + 128, 0, 8, 0, 0]), Ok(0));
    m.vm.put(p, 0x4000).unwrap();
    assert_eq!(call(&mut m, 13, [10, p, 0, 8, 0, 0]), Ok(0));
    switch(&mut m, &mut regs, 1);
    // No default-action SIGTERM can kill an inner init. A handled
    // signal is delivered by the ordinary signal path with si_pid=0.
    assert_eq!(call(&mut m, 62, [init, 15, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 62, [init, 10, 0, 0, 0, 0]), Ok(0));
    switch(&mut m, &mut regs, init);
    m.deliver(&mut regs).unwrap();
    assert_eq!(m.exit, None);
    assert_eq!(call(&mut m, 128, [p + 128, p + 256, 0, 8, 0, 0]), Ok(10));
    assert_eq!(m.vm.word(p + 272).unwrap() as u32, 0);
    switch(&mut m, &mut regs, 1);
    assert_eq!(call(&mut m, 62, [init, 9, 0, 0, 0, 0]), Ok(0));
    switch(&mut m, &mut regs, init);
    m.deliver(&mut regs).unwrap();
    assert_eq!(m.exit, Some(137));
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    m.vm.put(p + 128, 1 << 16).unwrap();
    assert_eq!(call(&mut m, 128, [p + 128, p + 256, 0, 8, 0, 0]), Ok(17));
    assert_eq!(m.vm.word(p + 272).unwrap() as u32, init as u32);
    assert_eq!(m.vm.word(p + 280), Ok(9));
    assert_eq!(m.wait4([init, p, 0, 0, 0, 0]), Ok(init));
    assert_eq!(m.vm.word(p), Ok(9));
}

#[test]
fn fork_tid_stores_and_a_thread_use_the_local_number_even_with_gaps() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let init = spawn(&mut m, &mut regs, FLAGS);
    switch(&mut m, &mut regs, 1);
    let outside = spawn(&mut m, &mut regs, SIGCHLD);
    switch(&mut m, &mut regs, init);
    let child = call(&mut m, 56, [SIGCHLD | 0x1100000, 0, p, p + 8, 0, 0]).unwrap();
    assert_eq!((child, outside, m.vm.word(p)), (3, 3, Ok(3)));
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!((m.family.pid(), m.tid, m.vm.word(p + 8)), (4, 3, Ok(3)));
    assert_eq!(m.vm.word(p), Ok(0));
    let thread = call(&mut m, 56, [0x1110f00, p + 4096, p + 16, p + 24, 0, 0]).unwrap();
    assert_eq!(thread, 4);
    assert_eq!(m.vm.word(p + 16), Ok(4));
    assert_eq!(m.vm.word(p + 24), Ok(4));
    assert_eq!(call(&mut m, 234, [child, thread, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 234, [4, thread, 0, 0, 0, 0]), Err(3));
    switch(&mut m, &mut regs, 1);
    // The outer view includes thread ID 5. It cannot reap process 4.
    assert_eq!(call(&mut m, 145, [5, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.wait4([4, 0, 1, 0, 0, 0]), Err(10));
    switch(&mut m, &mut regs, init);
    assert_eq!(call(&mut m, 145, [2, 0, 0, 0, 0, 0]), Err(3));
    assert_eq!(call(&mut m, 145, [thread, 0, 0, 0, 0, 0]), Ok(0));
}

#[cfg(not(feature = "tools"))]
#[test]
fn a_faulted_inner_init_does_not_end_the_invocation() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let init = spawn(&mut m, &mut regs, FLAGS);
    spawn(&mut m, &mut regs, SIGCHLD);
    switch(&mut m, &mut regs, init);
    assert_eq!(m.retire_faulted_child(&mut regs), Ok(true));
    assert_eq!((m.family.pid(), m.family.count(), m.exit), (1, 0, None));
    assert_eq!(m.wait4([init, p, 0, 0, 0, 0]), Ok(init));
    assert_eq!(m.vm.word(p), Ok(11));
    assert_eq!(m.wait4([u64::MAX, p, 1, 0, 0, 0]), Err(10));
}

mod private;
