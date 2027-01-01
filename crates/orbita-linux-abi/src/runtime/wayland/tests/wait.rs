//! Use actual dispatch ordering. Direct event_syscall calls would skip
//! the bounded socket service performed between application stops.
use super::*;
use crate::runtime::Registers;

fn syscall(m: &mut Machine<'_>, number: u64, args: [u64; 6]) -> u64 {
    m.dispatch(
        &mut Registers {
            rax: number,
            ..Registers::default()
        },
        args,
    )
    .unwrap()
    .unwrap()
}

fn first_wait(number: u64) {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    let p = m.vm.allocate(128 * 1024, 4096, 3).unwrap();
    let address = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, address).unwrap();
    let fd = syscall(&mut m, 41, [1, 1, 0, 0, 0, 0]);
    assert_eq!(
        syscall(&mut m, 42, [fd, p, address.len() as u64, 0, 0, 0]),
        0
    );
    let mut bytes = Vec::new();
    event(&mut bytes, 1, 1, &[Word(2)]).unwrap();
    event(
        &mut bytes,
        2,
        0,
        &[Word(1), Text("wl_compositor"), Word(4), Word(3)],
    )
    .unwrap();
    event(&mut bytes, 3, 1, &[Word(4)]).unwrap();
    let write = |m: &mut Machine<'_>, bytes: &[u8]| {
        m.vm.write(p, bytes).unwrap();
        let len = bytes.len() as u64;
        assert_eq!(syscall(m, 1, [fd, p, len, 0, 0, 0]), len);
    };
    write(&mut m, &bytes);
    assert!(syscall(&mut m, 0, [fd, p, 4096, 0, 0, 0]) > 0);
    let slot = p + 96 * 1024;
    let timeout = slot + 64;
    let wait = if matches!(number, 7 | 271) {
        m.vm.put(slot, fd | (1 << 32)).unwrap();
        [slot, 1, if number == 271 { timeout } else { 0 }, 0, 0, 0]
    } else {
        let ep = syscall(&mut m, 291, [0; 6]);
        m.vm.put(slot, 0x8000_0001).unwrap();
        m.vm.put(slot + 4, 0x12ab).unwrap();
        assert_eq!(syscall(&mut m, 233, [ep, 1, fd, slot, 0, 0]), 0);
        [ep, slot, 1, if number == 441 { timeout } else { 0 }, 0, 0]
    };
    assert_eq!(syscall(&mut m, number, wait), 0);

    // Fill one service turn with valid requests that do not produce
    // events. The trailing wl_display.sync is still in the same write.
    bytes.clear();
    while bytes.len() < 8 * 8192 {
        event(&mut bytes, 4, 1, &[Word(0), Word(0), Word(1), Word(1)]).unwrap();
    }
    event(&mut bytes, 1, 0, &[Word(5)]).unwrap();
    write(&mut m, &bytes);
    assert_eq!(syscall(&mut m, number, wait), 1, "syscall {number}");
    if matches!(number, 7 | 271) {
        assert_eq!(m.vm.word(slot).unwrap() >> 48, 1);
    } else {
        assert_eq!(m.vm.word(slot).unwrap() as u32, 1);
        assert_eq!(m.vm.word(slot + 4), Ok(0x12ab));
        assert_eq!(syscall(&mut m, number, wait), 0);
    }
    assert_eq!(syscall(&mut m, 0, [fd, p, 4096, 0, 0, 0]), 24);
    assert_eq!(m.vm.word(p), Ok(5 | (12 << 48)));
    assert_eq!(m.vm.word(p + 12), Ok(1 | (1 << 32) | (12 << 48)));
    assert_eq!(m.vm.word(p + 20).unwrap() as u32, 5);
    assert_eq!(syscall(&mut m, number, wait), 0);
}

#[test]
fn first_poll_sees_the_sync_after_a_full_display_turn() {
    first_wait(7);
}

#[test]
fn first_ppoll_sees_the_sync_after_a_full_display_turn() {
    first_wait(271);
}

#[test]
fn first_epoll_wait_sees_the_sync_after_a_full_display_turn() {
    first_wait(232);
}

#[test]
fn first_epoll_pwait_sees_the_sync_after_a_full_display_turn() {
    first_wait(281);
}

#[test]
fn first_epoll_pwait2_sees_the_sync_after_a_full_display_turn() {
    first_wait(441);
}

#[cfg(not(feature = "tools"))]
mod keyboard;
