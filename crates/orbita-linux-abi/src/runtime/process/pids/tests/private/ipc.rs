//! A controller learns the outer PID from a private grandchild's
//! SCM_CREDENTIALS. Its manager relays that ID without granting authority.
use super::*;

const CMSG_CLOEXEC: u64 = 0x4000_0000;

fn packet(m: &mut Machine<'_>, q: u64, control: u64) {
    m.vm.write(q, &[0; 160]).unwrap();
    for (offset, value) in [
        (16, q + 128),
        (24, 1),
        (32, q + 64),
        (40, control),
        (128, q + 144),
        (136, 4),
    ] {
        m.vm.put(q + offset, value).unwrap();
    }
}

fn close(m: &mut Machine<'_>, fd: u64) {
    assert_eq!(call(m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
}

fn peer(m: &mut Machine<'_>, q: u64, fd: u64, pid: u64) {
    m.vm.put(q + 192, 12).unwrap();
    assert_eq!(call(m, 55, [fd, 1, 17, q + 200, q + 192, 0]), Ok(0));
    assert_eq!(m.vm.word(q + 200), Ok(pid | (1000 << 32)));
    assert_eq!(m.vm.word(q + 208).unwrap() as u32, 1000);
}

#[test]
fn private_child_pid_crosses_an_oracle_socket_and_returns_through_a_pipe() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let q = p + 4096;
    assert_eq!(call(&mut m, 53, [1, 5, 0, q + 256, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(q + 256), Ok(3 | (4 << 32)));
    let init = enter(&mut m, &mut r, p);
    close(&mut m, 3);
    switch(&mut m, &mut r, 1);
    close(&mut m, 4);

    // The second pair does not exist at fork, so the manager cannot use
    // any pre-existing number for the sender's open file description.
    assert_eq!(call(&mut m, 53, [1, 5, 0, q + 256, 0, 0]), Ok(0));
    let pair = m.vm.word(q + 256).unwrap();
    let reader = pair & 0xffff_ffff;
    let writer = pair >> 32;
    m.vm.put(q + 192, 1).unwrap();
    assert_eq!(call(&mut m, 54, [reader, 1, 16, q + 192, 4, 0]), Ok(0));
    packet(&mut m, q, 24);
    for (offset, value) in [(64, 20), (72, 1 | 1 << 32), (80, writer)] {
        m.vm.put(q + offset, value).unwrap();
    }
    assert_eq!(call(&mut m, 46, [3, q, 0, 0, 0, 0]), Ok(4));
    close(&mut m, writer);

    switch(&mut m, &mut r, init);
    packet(&mut m, q, 64);
    assert_eq!(call(&mut m, 47, [4, q, CMSG_CLOEXEC, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.word(q + 40), Ok(24));
    assert_eq!(m.vm.word(q + 48), Ok(CMSG_CLOEXEC));
    assert_eq!(m.vm.word(q + 72), Ok(1 | 1 << 32));
    let oracle = m.vm.word(q + 80).unwrap() & 0xffff_ffff;
    assert_ne!(oracle, writer);
    assert_eq!(call(&mut m, 72, [oracle, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(call(&mut m, 22, [q + 264, 0, 0, 0, 0, 0]), Ok(0));
    let pipe = m.vm.word(q + 264).unwrap();
    let input = pipe & 0xffff_ffff;
    let output = pipe >> 32;
    let child = spawn(&mut m, &mut r, NEXT);
    let raw = m.family.pid();
    assert_ne!(child, raw);
    assert_eq!(call(&mut m, 39, [0; 6]), Ok(1));
    assert_eq!(call(&mut m, 110, [0; 6]), Ok(0));
    assert_eq!(set(&mut m, p, 0), Ok(0));
    assert_eq!(read(&mut m, p, 0), 0);
    assert_eq!(set(&mut m, p, BOTH), Err(1));
    peer(&mut m, q, oracle, 0);
    close(&mut m, 4);
    close(&mut m, output);
    packet(&mut m, q, 0);
    assert_eq!(call(&mut m, 46, [oracle, q, 0, 0, 0, 0]), Ok(4));
    close(&mut m, oracle);

    // read blocks until the manager has received and forwarded the PID.
    let receive = [input, q + 144, 4, 0, 0, 0];
    assert_eq!(call(&mut m, 0, receive), Err(11));
    assert!(m.defer_local_io(0, receive));
    r.rax = 0;
    r.rdi = input;
    r.rsi = q + 144;
    r.rdx = 4;
    switch(&mut m, &mut r, 1);
    peer(&mut m, q, reader, 1);
    packet(&mut m, q, 64);
    assert_eq!(call(&mut m, 47, [reader, q, 0, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.word(q + 40), Ok(32));
    assert_eq!(m.vm.word(q + 48), Ok(0));
    assert_eq!(m.vm.word(q + 64), Ok(28));
    assert_eq!(m.vm.word(q + 72), Ok(1 | 2 << 32));
    let sender = m.vm.word(q + 80).unwrap();
    assert_eq!(sender, raw | (1000 << 32));
    assert_eq!(m.vm.word(q + 88).unwrap() as u32, 1000);
    assert_eq!(call(&mut m, 62, [raw, 9, 0, 0, 0, 0]), Err(3));
    assert_eq!(call(&mut m, 61, [raw, 0, 1, 0, 0, 0]), Err(10));
    packet(&mut m, q, 0);
    m.vm.put(q + 144, sender & 0xffff_ffff).unwrap();
    assert_eq!(call(&mut m, 46, [3, q, 0, 0, 0, 0]), Ok(4));

    switch(&mut m, &mut r, init);
    close(&mut m, oracle);
    close(&mut m, input);
    packet(&mut m, q, 64);
    assert_eq!(call(&mut m, 47, [4, q, 0, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.word(q + 40), Ok(0));
    assert_eq!(m.vm.word(q + 144), Ok(raw));
    assert_eq!(call(&mut m, 1, [output, q + 144, 4, 0, 0, 0]), Ok(4));
    close(&mut m, output);
    assert_eq!(read(&mut m, p, 0), BOTH);
    switch(&mut m, &mut r, raw);
    assert!(m.tasks.take_io_retry());
    assert_eq!([r.rax, r.rdi, r.rsi, r.rdx], [0, input, q + 144, 4]);
    assert_eq!(call(&mut m, 0, receive), Ok(4));
    assert_eq!(m.vm.word(q + 144), Ok(raw));
    assert_eq!(call(&mut m, 39, [0; 6]), Ok(1));
    assert_eq!(call(&mut m, 62, [raw, 0, 0, 0, 0, 0]), Err(3));
    exit(&mut m, &mut r, 11);

    switch(&mut m, &mut r, init);
    m.vm.put(p + 128, 1 << 16).unwrap();
    assert_eq!(call(&mut m, 128, [p + 128, p + 256, 0, 8, 0, 0]), Ok(17));
    assert_eq!(m.vm.word(p + 272).unwrap() as u32, child as u32);
    assert_eq!(m.vm.word(p + 280).unwrap() as u32, 11);
    assert_eq!(m.wait4([child, p, 0, 0, 0, 0]), Ok(child));
    assert_eq!(m.vm.word(p).unwrap() as u32, 11 << 8);
    exit(&mut m, &mut r, 0);
    assert_eq!(m.wait4([init, 0, 0, 0, 0, 0]), Ok(init));
}

#[test]
fn exhausting_private_child_slots_is_reversible_and_never_consumes_an_id() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let init = enter(&mut m, &mut r, p);
    let cap = crate::context::PARKED_SPACES - 1;
    // Test the table ceiling separately from the default RLIMIT_NPROC.
    // Production callers cannot raise the hard limit this way.
    m.limits[6] = (cap as u64 + 2, cap as u64 + 2);
    let mut children = Vec::new();
    while m.family.count() < cap {
        let id = spawn(&mut m, &mut r, NEXT);
        children.push((id, m.family.pid()));
        switch(&mut m, &mut r, init);
    }
    let next = m.family.next;
    assert_eq!(call(&mut m, 56, [NEXT, 0, 0, 0, 0, 0]), Err(11));
    assert_eq!(m.family.next, next);
    assert_eq!(m.family.count(), cap);
    assert_eq!(m.family.slot(), Err(11));
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    assert!(format!("{}", m.family.active.diagnostics).contains("clone_eagain=PrivatePidLimit"));
    let (id, raw) = children.pop().unwrap();
    switch(&mut m, &mut r, raw);
    exit(&mut m, &mut r, 12);
    switch(&mut m, &mut r, init);
    assert_eq!(m.wait4([id, p, 0, 0, 0, 0]), Ok(id));
    assert_eq!(m.vm.word(p).unwrap() as u32, 12 << 8);
    let free = m.family.slot().unwrap();
    assert!(free > 0 && free < crate::context::PARKED_SPACES as u32);
    let replacement = spawn(&mut m, &mut r, NEXT);
    assert_ne!(replacement, id);
    assert_eq!(m.family.count(), cap);
    switch(&mut m, &mut r, init);
    exit(&mut m, &mut r, 0);
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.wait4([init, 0, 0, 0, 0, 0]), Ok(init));
    assert_eq!(m.family.count(), 0);
}
