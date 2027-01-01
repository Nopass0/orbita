//! Two private connections, three runnable threads, no implicit display
//! service. Exercise the same dispatch and wake paths as an application.
use super::*;

#[test]
fn a_keymap_wakes_only_the_waiter_on_that_connection() {
    for late in [false, true] {
        two_connections(late);
    }
}

fn two_connections(late: bool) {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    m.enable_display_keyboard().unwrap();
    m.display.as_mut().unwrap().interactive = true;
    let p = m.vm.allocate(32768, 4096, 3).unwrap();
    let address = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, address).unwrap();
    let connect = |m: &mut Machine<'_>| {
        let fd = syscall(m, 41, [1, 1, 0, 0, 0, 0]);
        assert_eq!(syscall(m, 42, [fd, p, address.len() as u64, 0, 0, 0]), 0);
        fd
    };
    let first = connect(&mut m);
    let second = connect(&mut m);
    let write = |m: &mut Machine<'_>, fd, bytes: &[u8]| {
        m.vm.write(p, bytes).unwrap();
        let len = bytes.len() as u64;
        assert_eq!(syscall(m, 1, [fd, p, len, 0, 0, 0]), len);
    };
    let mut batch = Vec::new();
    event(&mut batch, 1, 1, &[Word(2)]).unwrap();
    event(
        &mut batch,
        2,
        0,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
    )
    .unwrap();
    write(&mut m, second, &batch);
    assert!(syscall(&mut m, 0, [second, p, 4096, 0, 0, 0]) > 32);

    // The primary loop waits on an eventfd, a pipe and the first display.
    let poll = p + 4096;
    let counter = syscall(&mut m, 290, [0; 6]);
    assert_eq!(syscall(&mut m, 293, [poll, 0, 0, 0, 0, 0]), 0);
    let pipe = m.vm.word(poll).unwrap() & 0xffff_ffff;
    for (i, fd) in [counter, pipe, first].into_iter().enumerate() {
        m.vm.put(poll + 8 * i as u64, fd | (1 << 32)).unwrap();
    }
    let ep = syscall(&mut m, 291, [0; 6]);
    let watch = poll + 64;
    m.vm.put(watch, (1 << 31) | 1).unwrap();
    m.vm.put(watch + 4, 19).unwrap();
    let register = |m: &mut Machine<'_>, fd| {
        assert_eq!(syscall(m, 233, [ep, 1, fd, watch, 0, 0]), 0);
    };
    if !late {
        register(&mut m, second);
    }
    let alias = syscall(&mut m, 32, [second, 0, 0, 0, 0, 0]);
    assert_eq!(syscall(&mut m, 3, [second, 0, 0, 0, 0, 0]), 0);
    let leader = m.tid;
    let waiter = syscall(&mut m, 56, [0x10100, p + 32768, 0, 0, 0, 0]);
    let writer = syscall(&mut m, 56, [0x10100, p + 28672, 0, 0, 0, 0]);
    let mut regs = Registers::default();
    assert_eq!(syscall(&mut m, 271, [poll, 3, 0, 0, 0, 0]), 0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.tid, waiter);
    let slot = poll + 128;
    assert_eq!(syscall(&mut m, 232, [ep, slot, 1, u64::MAX, 0, 0]), 0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.tid, writer);

    batch.clear();
    event(&mut batch, 12, 1, &[Word(13)]).unwrap();
    write(&mut m, alias, &batch);
    if late {
        // The other display's ready reply must never satisfy the leader's
        // ppoll. Adding the existing socket later must report its readiness.
        syscall(&mut m, 24, [0; 6]);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, writer);
        register(&mut m, alias);
    }
    assert_eq!(syscall(&mut m, 202, [poll + 192, 128, 0, 0, 0, 0]), 0);
    m.rotate(&mut regs, false).unwrap();
    assert!(!m.scheduler_parked);
    assert_eq!((m.tid, regs.rax), (waiter, 1));
    assert_eq!(m.vm.word(slot + 4), Ok(19));
    assert_eq!(m.vm.word(poll + 16).unwrap() >> 48, 0);
    assert_eq!(syscall(&mut m, 16, [alias, 0x541b, p, 0, 0, 0]), 0);
    assert_eq!(m.vm.word(p).unwrap() as u32, 32);
    assert_eq!(syscall(&mut m, 232, [ep, slot, 1, 0, 0, 0]), 0);

    m.vm.write(p, &[0; 160]).unwrap();
    for (off, value) in [
        (16, p + 128),
        (24, 1),
        (32, p + 64),
        (40, 24),
        (128, p + 256),
        (136, 512),
    ] {
        m.vm.put(p + off, value).unwrap();
    }
    assert_eq!(syscall(&mut m, 47, [alias, p, 0, 0, 0, 0]), 32);
    assert_eq!(m.vm.word(p + 40), Ok(24));
    assert_eq!(m.vm.word(p + 48).unwrap() as u32, 0);
    assert_eq!(m.vm.word(p + 256), Ok(13 | (16 << 48)));
    assert_eq!(m.vm.word(p + 272), Ok(13 | (5 << 32) | (16 << 48)));
    let map = m.vm.word(p + 80).unwrap() & 0xffff_ffff;
    let bytes = keymap::build();
    let length = bytes.len() as u64;
    assert_eq!(m.vm.word(p + 264), Ok(1 | (length << 32)));
    assert_eq!(syscall(&mut m, 0, [map, p + 8192, length, 0, 0, 0]), length);
    assert_eq!(m.vm.read(p + 8192, bytes.len()).unwrap(), bytes);

    batch.clear();
    event(&mut batch, 1, 0, &[Word(2)]).unwrap();
    write(&mut m, first, &batch);
    syscall(&mut m, 24, [0; 6]);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!((m.tid, regs.rax), (leader, 1));
    assert_eq!(m.vm.word(poll + 16).unwrap() >> 48, 1);
    assert_eq!(syscall(&mut m, 0, [first, p, 4096, 0, 0, 0]), 24);
}
