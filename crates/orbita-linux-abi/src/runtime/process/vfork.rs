//! Linux vfork/posix_spawn use a shared address space until exec or exit.
use super::*;

const SPAWN: u64 = VM | VFORK | SIGCHLD;

mod child_exit;
mod reporter;

#[test]
fn failed_spawn_reports_errno_via_the_callers_memory_before_wait() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/missing-program\0").unwrap();
    let pid = m.fork_process(&r, [SPAWN, p + 4096, 0, 0, 0, 0]).unwrap();
    r.rax = pid;
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), r.rax), (pid, 0));
    // posix_spawn writes the launch error through a pointer into its
    // caller's frame, independently of the wait status (127).
    let errno = m.execve(&mut r, p, 0, 0).unwrap_err();
    assert_eq!(errno, 2);
    m.vm.put(p + 128, errno as u64).unwrap();
    m.exit = Some(127);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), r.rax), (1, pid));
    assert_eq!(m.vm.word(p + 128), Ok(errno as u64));
    assert_eq!(m.wait4([pid, p + 136, 0, 0, 0, 0]), Ok(pid));
    assert_eq!(m.vm.word(p + 136), Ok(127 << 8));
}

#[test]
fn shared_mapping_follows_its_owner_past_an_unrelated_process() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(p, 1).unwrap();
    m.brk = p;
    let first = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    r.rax = first;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), first);
    let child = m.fork_process(&r, [SPAWN, p + 4096, 0, 0, 0, 0]).unwrap();
    r.rax = child;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.family.parked_memory().count(), 1);
    m.vm.put(p, 42).unwrap();
    m.brk = p + 512;
    let extra = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.put(extra, 73).unwrap();
    m.vm.protect(p, 4096, 1).unwrap();
    // The next process is the grandparent with a private image. The
    // vfork child dies, leaving the inactive shared image to its parent.
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), m.brk), (1, p));
    assert_eq!(m.vm.word(p), Ok(1));
    assert!(m.vm.word(extra).is_err());
    m.vm.put(p, 2).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.family.pid(), m.brk, r.rax), (first, p + 512, child));
    assert_eq!(m.vm.word(p), Ok(42));
    assert!(m.vm.put(p, 0).is_err());
    assert_eq!(m.vm.word(extra), Ok(73));
    assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.parked_memory().count(), 0);
    assert_eq!(m.vm.word(p), Ok(2));
}

#[test]
fn a_private_fork_between_two_shared_peers_preserves_the_single_mapping() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let id = m.fork_process(&r, [SPAWN, p + 4096, 0, 0, 0, 0]).unwrap();
    r.rax = id;
    m.rotate(&mut r, false).unwrap();
    m.vm.put(p, 11).unwrap();
    let helper = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    r.rax = helper;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), helper);
    assert_eq!(m.family.parked_memory().count(), 1);
    m.vm.put(p, 99).unwrap();
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), r.rax), (id, helper));
    assert_eq!(m.vm.word(p), Ok(11));
    assert_eq!(m.wait4([helper, 0, 0, 0, 0, 0]), Ok(helper));
    m.vm.put(p, 12).unwrap();
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!((m.family.pid(), r.rax), (1, id));
    assert_eq!(m.vm.word(p), Ok(12));
}

#[test]
fn clone3_clear_sighand_only_resets_caught_handlers_in_the_child() {
    const CLEAR: u64 = 1 << 32;
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let install = |m: &mut Machine<'_>, sig, handler| {
        let mut a = Registers {
            rax: 13,
            ..Default::default()
        };
        m.vm.put(p + 128, handler).unwrap();
        assert_eq!(m.syscall(&mut a, [sig, p + 128, 0, 8, 0, 0]), Ok(0));
    };
    let get = |m: &mut Machine<'_>, sig| {
        let mut a = Registers {
            rax: 13,
            ..Default::default()
        };
        assert_eq!(m.syscall(&mut a, [sig, 0, p + 160, 8, 0, 0]), Ok(0));
        m.vm.word(p + 160).unwrap()
    };
    install(&mut m, 10, p + 1024);
    install(&mut m, 12, 1);
    m.vm.put(p + 32, SIGCHLD).unwrap();
    m.vm.put(p + 40, p + 4096).unwrap();
    m.vm.put(p + 48, 4096).unwrap();
    for (flags, code) in [(CLEAR | 0x800, 22), (1 << 33, 38)] {
        m.vm.put(p, flags).unwrap();
        assert_eq!(m.clone3(&r, p, 88), Err(code));
        assert_eq!(m.family.count(), 0);
    }
    assert_eq!(m.fork_process(&r, [SPAWN | CLEAR, 0, 0, 0, 0, 0]), Err(38));
    m.vm.put(p, CLEAR | VM | VFORK).unwrap();
    let id = m.clone3(&r, p, 88).unwrap();
    r.rax = id;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), id);
    assert_eq!(get(&mut m, 10), 0);
    assert_eq!(get(&mut m, 12), 1);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(get(&mut m, 10), p + 1024);
    assert_eq!(get(&mut m, 12), 1);
}

#[test]
fn vfork_without_clone_vm_still_makes_a_private_image() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let id = m
        .fork_process(&r, [VFORK | SIGCHLD, 0, 0, 0, 0, 0])
        .unwrap();
    r.rax = id;
    m.rotate(&mut r, false).unwrap();
    m.vm.put(p, 138).unwrap();
    assert_eq!(m.family.parked_memory().count(), 1);
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.vm.word(p), Ok(0));
    assert_eq!(m.family.pid(), 1);
}
