//! Verify the process-wide filesystem context through x86-64 guest syscalls.
use super::super::{FS, Machine, NEWUSER, Registers, Result, SIGCHLD, Store};

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
}

fn fork(m: &mut Machine<'_>, regs: &mut Registers, flags: u64) -> u64 {
    let pid = call(m, 56, [flags | SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = pid;
    m.rotate(regs, false).unwrap();
    assert_eq!(regs.rax, 0);
    pid
}

fn turn(m: &mut Machine<'_>, regs: &mut Registers, pid: u64) {
    for _ in 0..=m.family.count() {
        if m.family.pid() == pid {
            return;
        }
        m.rotate(regs, true).unwrap();
    }
    panic!("process {pid} stayed blocked");
}

fn path(m: &mut Machine<'_>, p: u64, expected: &[u8]) {
    assert_eq!(call(m, 79, [p, 256, 0, 0, 0, 0]), Ok(expected.len() as u64));
    assert_eq!(m.vm.read(p, expected.len()).unwrap(), expected);
}

#[test]
fn cwd_fchdir_and_creation_mask_travel_both_ways_but_memory_and_fds_are_private() {
    for clone3 in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut regs = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/home\0").unwrap();
        let fd = call(&mut m, 2, [p, 0x10000, 0, 0, 0, 0]).unwrap();
        let child = if clone3 {
            m.vm.put(p + 512, FS).unwrap();
            m.vm.put(p + 544, SIGCHLD).unwrap();
            let id = call(&mut m, 435, [p + 512, 88, 0, 0, 0, 0]).unwrap();
            regs.rax = id;
            m.rotate(&mut regs, false).unwrap();
            id
        } else {
            fork(&mut m, &mut regs, FS)
        };
        assert_eq!(call(&mut m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        m.vm.write(p, b"/tmp\0").unwrap();
        assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 95, [0o1027, 0, 0, 0, 0, 0]), Ok(0o022));
        turn(&mut m, &mut regs, 1);
        assert_eq!(m.vm.read(p, 6).unwrap(), b"/home\0");
        path(&mut m, p, b"/tmp\0");
        m.vm.write(p, b"report\0").unwrap();
        call(&mut m, 85, [p, 0o666, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.permissions("/tmp/report"), Some(0o640));
        assert_eq!(call(&mut m, 81, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 95, [0o077, 0, 0, 0, 0, 0]), Ok(0o027));
        turn(&mut m, &mut regs, child);
        path(&mut m, p, b"/home\0");
        assert_eq!(call(&mut m, 95, [0o002, 0, 0, 0, 0, 0]), Ok(0o077));
        m.exit = Some(12);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.wait4([child, 0, 0, 0, 0, 0]), Ok(child));
        assert_eq!(call(&mut m, 95, [0o022, 0, 0, 0, 0, 0]), Ok(0o002));
    }
}

#[test]
fn a_private_fork_does_not_publish_back_to_the_group_even_after_a_rename() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut regs = Registers::default();
    let first = fork(&mut m, &mut regs, FS);
    let second = fork(&mut m, &mut regs, FS);
    m.vm.write(p, b"/tmp/from\0").unwrap();
    call(&mut m, 83, [p, 0o755, 0, 0, 0, 0]).unwrap();
    call(&mut m, 80, [p, 0, 0, 0, 0, 0]).unwrap();
    call(&mut m, 95, [0o007, 0, 0, 0, 0, 0]).unwrap();
    let private = fork(&mut m, &mut regs, 0);
    m.vm.write(p + 256, b"/tmp/to\0").unwrap();
    assert_eq!(call(&mut m, 82, [p, p + 256, 0, 0, 0, 0]), Ok(0));
    path(&mut m, p, b"/tmp/to\0");
    m.vm.write(p, b"/home\0").unwrap();
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 95, [0o077, 0, 0, 0, 0, 0]), Ok(0o007));
    for pid in [1, first, second] {
        turn(&mut m, &mut regs, pid);
        path(&mut m, p, b"/tmp/to\0");
        assert_eq!(call(&mut m, 95, [0o007, 0, 0, 0, 0, 0]), Ok(0o007));
    }
    turn(&mut m, &mut regs, first);
    m.exit = Some(0);
    m.rotate(&mut regs, false).unwrap();
    turn(&mut m, &mut regs, second);
    m.vm.write(p, b"/tmp\0").unwrap();
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Ok(0));
    turn(&mut m, &mut regs, 1);
    path(&mut m, p, b"/tmp\0");
    turn(&mut m, &mut regs, private);
    path(&mut m, p, b"/home\0");
}

#[test]
fn failed_directory_changes_are_private_and_denied_search_cannot_be_shared() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut regs = Registers::default();
    m.vm.write(p, b"/tmp/restricted\0").unwrap();
    call(&mut m, 83, [p, 0o700, 0, 0, 0, 0]).unwrap();
    let fd = call(&mut m, 2, [p, 0x10000, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 90, [p, 0o600, 0, 0, 0, 0]), Ok(0));
    fork(&mut m, &mut regs, FS);
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 81, [fd, 0, 0, 0, 0, 0]), Err(13));
    m.vm.write(p, b"/tmp/missing\0").unwrap();
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Err(2));
    path(&mut m, p, b"/home\0");
    turn(&mut m, &mut regs, 1);
    path(&mut m, p, b"/home\0");
}

#[test]
fn unsharing_user_ids_detaches_cwd_and_mode_only_on_success() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut regs = Registers::default();
    let child = fork(&mut m, &mut regs, FS);
    assert_eq!(call(&mut m, 272, [NEWUSER | 17, 0, 0, 0, 0, 0]), Err(22));
    m.vm.write(p, b"/tmp\0").unwrap();
    call(&mut m, 80, [p, 0, 0, 0, 0, 0]).unwrap();
    call(&mut m, 95, [0o077, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 272, [NEWUSER, 0, 0, 0, 0, 0]), Ok(0));
    m.vm.write(p, b"/home\0").unwrap();
    call(&mut m, 80, [p, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 95, [0o002, 0, 0, 0, 0, 0]), Ok(0o077));
    turn(&mut m, &mut regs, 1);
    assert!(m.family.userns().initial());
    path(&mut m, p, b"/tmp\0");
    assert_eq!(call(&mut m, 95, [0o022, 0, 0, 0, 0, 0]), Ok(0o077));
    turn(&mut m, &mut regs, child);
    path(&mut m, p, b"/home\0");
    assert_eq!(call(&mut m, 95, [0o022, 0, 0, 0, 0, 0]), Ok(0o002));
}

#[test]
fn unsupported_flag_sets_and_invalid_stacks_cannot_link_peers() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for extra in [NEWUSER, 0x400, 0x100, 0x1000, 0x4000, 0x20000000] {
        let flags = FS | SIGCHLD | extra;
        assert_eq!(call(&mut m, 56, [flags, 0, 0, 0, 0, 0]), Err(22));
    }
    assert_eq!(call(&mut m, 56, [FS | SIGCHLD, 8, 0, 0, 0, 0]), Err(14));
    assert_eq!((m.family.count(), m.family.active.fs_group), (0, None));
    assert_eq!(m.family.next, 1);
}
