//! Exercise the actual dispatch, scheduler and retry path used by eventfd.
use super::*;
use crate::store::Store;

fn rotate(m: &mut Machine<'_>, r: &mut Registers, next: u64, retry: bool) {
    m.yield_thread();
    m.rotate(r, false).unwrap();
    assert_eq!(m.tid, next);
    assert_eq!(m.tasks.take_io_retry(), retry);
    assert!(!m.tasks.take_io_retry());
}

fn call(fd: u64, p: u64, write: bool) -> (Registers, [u64; 6]) {
    (
        Registers {
            rax: u64::from(write),
            rdi: fd,
            rsi: p,
            rdx: 8,
            ..Default::default()
        },
        [fd, p, 8, 0, 0, 0],
    )
}

#[test]
fn reader_sleeps_until_the_shared_counter_is_nonzero_and_consumes_only_on_retry() {
    for create in [284, 290] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(create, [0; 6]).unwrap();
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let (mut r, args) = call(fd, p, false);
        let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        m.vm.put(p, 123).unwrap();
        assert_eq!(m.dispatch(&mut r, args), None);
        rotate(&mut m, &mut r, sibling, false);
        assert!(m.tasks.blocked_at_tick(Instant::now(), &m.events));
        assert_eq!(m.events.write(alias as i32, &0u64.to_le_bytes(), 1), Ok(8));
        rotate(&mut m, &mut r, sibling, false);
        assert_eq!(m.events.write(alias as i32, &42u64.to_le_bytes(), 1), Ok(8));
        assert!(!m.tasks.blocked_at_tick(Instant::now(), &m.events));
        rotate(&mut m, &mut r, 1, true);
        assert_eq!((r.rax, r.rdi, r.rsi, r.rdx), (0, fd, p, 8));
        assert_eq!(m.vm.word(p), Ok(123));
        assert_eq!(m.dispatch(&mut r, args), Some(Ok(8)));
        assert_eq!(m.vm.word(p), Ok(42));
        assert_eq!(m.files(0, args), Err(11));
    }
}

#[test]
fn semaphore_overflow_never_spins_even_if_pollout_can_add_one() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = m.event_syscall(290, [0, 1, 0, 0, 0, 0]).unwrap();
    let (mut r, args) = call(fd, p, true);
    let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
    assert_eq!(
        m.events.write(fd as i32, &(u64::MAX - 2).to_le_bytes(), 1),
        Ok(8)
    );
    m.vm.put(p, 3).unwrap();
    for _ in 0..2 {
        assert_eq!(m.dispatch(&mut r, args), None);
        rotate(&mut m, &mut r, sibling, false);
        for _ in 0..8 {
            assert!(m.tasks.blocked_at_tick(Instant::now(), &m.events));
            rotate(&mut m, &mut r, sibling, false);
        }
        assert_eq!(m.files(0, [fd, p + 8, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.word(p + 8), Ok(1));
        rotate(&mut m, &mut r, 1, true);
        assert_eq!((r.rax, r.rdi, r.rsi, r.rdx), (1, fd, p, 8));
    }
    assert_eq!(m.dispatch(&mut r, args), Some(Ok(8)));
    m.vm.put(p, 1).unwrap();
    assert_eq!(m.files(1, args), Err(11));
}

#[test]
fn nonblocking_operations_and_invalid_arguments_never_enter_the_wait_queue() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = m.event_syscall(290, [0, 0x800, 0, 0, 0, 0]).unwrap();
    let (mut r, args) = call(fd, p, false);
    assert_eq!(m.dispatch(&mut r, args), Some(Err(11)));
    r.rax = 1;
    m.vm.put(p, u64::MAX - 1).unwrap();
    assert_eq!(m.dispatch(&mut r, args), Some(Ok(8)));
    assert_eq!(m.dispatch(&mut r, args), Some(Err(11)));
    assert_eq!(m.files(72, [fd, 4, 0, 0, 0, 0]), Ok(0));
    m.vm.put(p, u64::MAX).unwrap();
    assert_eq!(m.dispatch(&mut r, args), Some(Err(22)));
    assert!(m.tasks.wait.is_none());
}

#[test]
fn signals_and_descriptor_reuse_do_not_consume_an_unrelated_counter() {
    for signal in [false, true] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        let (mut r, args) = call(fd, p, false);
        let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.dispatch(&mut r, args), None);
        rotate(&mut m, &mut r, sibling, false);
        if signal {
            m.tasks.notify(1, 1 << 9);
            assert_eq!(m.events.write(fd as i32, &87u64.to_le_bytes(), 1), Ok(8));
        } else {
            assert!(m.close_fd(fd as i32));
            assert_eq!(m.event_syscall(290, [87, 0, 0, 0, 0, 0]), Ok(fd));
        }
        rotate(&mut m, &mut r, 1, false);
        assert_eq!(r.rax as i64, if signal { -4 } else { -9 });
        assert_eq!(m.files(0, args), Ok(8));
        assert_eq!(m.vm.word(p), Ok(87));
    }
}
