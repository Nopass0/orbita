//! Linux poll(2) and ppoll(2) of an epoll descriptor must observe a
//! readable queue without taking an edge or disarming a one-shot watch.
use super::*;
use crate::store::Store;

const READ: u32 = IN | RDNORM;
const COOKIE: u64 = 0x1234567890abcdef;

fn queue(m: &mut Machine<'_>, page: u64, fd: u64, mode: u32) -> u64 {
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(page, u64::from(IN | mode)).unwrap();
    m.vm.put(page + 4, COOKIE).unwrap();
    assert_eq!(m.event_syscall(233, [ep, 1, fd, page, 0, 0]), Ok(0));
    ep
}

fn probe(m: &mut Machine<'_>, page: u64, ep: u64, mask: u32, expected: u32) {
    let slot = ep | (u64::from(mask) << 32);
    for (call, timeout) in [(7, 0), (271, page + 64)] {
        m.vm.put(page + 24, slot | (0xffff << 48)).unwrap();
        assert_eq!(m.event_syscall(call, [page + 24, 1, timeout, 0, 0, 0]), Ok(u64::from(expected != 0)));
        assert_eq!(m.vm.word(page + 24), Ok(slot | (u64::from(expected) << 48)));
    }
}

#[test]
fn queue_polling_preserves_edge_rewrites_level_and_oneshot() {
    for mode in [0, EDGE, ONESHOT, EDGE | ONESHOT] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        let ep = queue(&mut m, p, fd, mode);
        let dup = m.files(32, [ep, 0, 0, 0, 0, 0]).unwrap();
        probe(&mut m, p, ep, READ | OUT, 0);
        m.events.write(fd as i32, &1u64.to_le_bytes(), 1).unwrap();
        probe(&mut m, p, ep, READ | OUT, READ);
        probe(&mut m, p, dup, RDNORM, RDNORM);
        probe(&mut m, p, ep, OUT, 0);
        assert_eq!(m.event_syscall(232, [dup, p + 40, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.vm.word(p + 44), Ok(COOKIE));
        probe(&mut m, p, ep, READ, if mode == 0 { READ } else { 0 });
        m.events.write(fd as i32, &1u64.to_le_bytes(), 1).unwrap();
        probe(&mut m, p, ep, IN, if mode & ONESHOT == 0 { IN } else { 0 });
        assert_eq!(m.event_syscall(233, [ep, 3, fd, p, 0, 0]), Ok(0));
        probe(&mut m, p, dup, READ, READ);
        m.events.read(&mut m.vm, fd as i32, p + 96, 8).unwrap();
        assert_eq!(m.vm.word(p + 96), Ok(2));
        probe(&mut m, p, ep, IN, 0);
        assert_eq!(m.event_syscall(232, [ep, p + 40, 1, 0, 0, 0]), Ok(0));
    }
}

#[test]
fn queue_poll_reports_readability_for_inner_hangup_and_stops_on_delete() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(m.event_syscall(22, [p, 0, 0, 0, 0, 0]), Ok(0));
    let pipe = m.vm.word(p).unwrap();
    let read = pipe & 0xffff_ffff;
    let ep = queue(&mut m, p, read, 0);
    probe(&mut m, p, ep, READ | OUT, 0);
    assert!(m.close_fd((pipe >> 32) as i32));
    probe(&mut m, p, ep, READ | OUT, READ);
    assert_eq!(m.event_syscall(232, [ep, p + 40, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p + 40).unwrap() as u32, HUP);
    assert_eq!(m.event_syscall(233, [ep, 2, read, 0, 0, 0]), Ok(0));
    probe(&mut m, p, ep, IN, 0);
}

#[cfg(not(feature = "tools"))]
#[test]
fn parked_queue_poll_wakes_without_draining_the_inner_event() {
    use crate::runtime::Registers;
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = m.event_syscall(290, [0; 6]).unwrap();
    let ep = queue(&mut m, p, fd, EDGE | ONESHOT);
    m.vm.put(p + 24, ep | (u64::from(IN) << 32)).unwrap();
    m.slice_deadline = Some(Instant::now() + Duration::from_secs(60));
    assert_eq!(m.event_syscall(7, [p + 24, 1, u64::MAX, 0, 0, 0]), Ok(0));
    let mut regs = Registers::default();
    m.rotate(&mut regs, false).unwrap();
    assert!(m.scheduler_parked);
    m.events.write(fd as i32, &1u64.to_le_bytes(), 1).unwrap();
    m.poll_runnable(&mut regs).unwrap();
    assert!(!m.scheduler_parked);
    assert_eq!(regs.rax, 1);
    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    {
        use alloc::string::ToString;
        let [checks, ready] = m.events.1;
        assert!(checks >= 2);
        assert_eq!(ready, 1);
        assert!(m.startup_activity().to_string().ends_with(&alloc::format!(" epolls={checks}/1")));
        assert_eq!(m.events.clone().1, [0; 2]);
    }
    assert_eq!(m.vm.word(p + 24).unwrap() >> 48, u64::from(IN));
    assert_eq!(m.event_syscall(232, [ep, p + 40, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p + 44), Ok(COOKIE));
    probe(&mut m, p, ep, IN, 0);
}

#[test]
fn repeated_poll_slots_preserve_requested_masks_across_batch_boundaries() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = m.event_syscall(290, [1, 0, 0, 0, 0, 0]).unwrap();
    let ep = queue(&mut m, p, fd, EDGE);
    let dup = m.files(32, [ep, 0, 0, 0, 0, 0]).unwrap();
    let table = p + 99;
    for i in 0..33 {
        let row = if i == 32 { dup | (u64::from(RDNORM) << 32) }
            else { ep | (u64::from(IN) << 32) };
        m.vm.put(table + i * 8, row).unwrap();
    }
    assert_eq!(m.event_syscall(7, [table, 33, 0, 0, 0, 0]), Ok(33));
    assert_eq!(m.vm.word(table).unwrap() >> 48, u64::from(IN));
    assert_eq!(m.vm.word(table + 256).unwrap() >> 48, u64::from(RDNORM));
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    assert_eq!(m.events.1, [1, 1]);
    assert_eq!(m.event_syscall(232, [ep, p + 40, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.event_syscall(7, [table, 33, 0, 0, 0, 0]), Ok(0));
}

#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
#[test]
fn parked_primary_ppoll_records_only_checked_interests_at_entry() {
    use crate::runtime::Registers;
    use alloc::string::ToString;
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let counter = m.event_syscall(290, [0; 6]).unwrap();
    let timer = m.event_syscall(283, [1, 0, 0, 0, 0, 0]).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap();
    let (read, write) = (pipe & 0xffff_ffff, pipe >> 32);
    m.network(53, [1, 1, 0, p + 128, 0, 0]).unwrap();
    let pair = m.vm.word(p + 128).unwrap() & 0xffff_ffff;
    let slots = [
        (counter, IN), (read, IN | OUT), (write, 0), (timer, IN), (ep, RDNORM), (pair, IN),
        (0xffff_ffff, IN | OUT),
    ];
    for (i, (fd, mask)) in slots.into_iter().enumerate() {
        m.vm.put(p + 8 * i as u64, fd | (u64::from(mask) << 32)).unwrap();
    }
    m.vm.put(p + 96, 60).unwrap();
    let args = [p, slots.len() as u64, p + 96, 0, 0, 0];
    assert_eq!(m.event_syscall(271, args), Ok(0));
    m.rotate(&mut regs, false).unwrap();
    assert!(m.scheduler_parked);
    assert_eq!(m.events.clone().2, None);
    let observed = " interests=6/1175/1171/2/128/0 ";
    assert!(m.startup_activity().to_string().contains(observed));
    m.vm.put(p, u64::MAX).unwrap();
    m.poll_runnable(&mut regs).unwrap();
    assert!(m.scheduler_parked);
    assert!(m.startup_activity().to_string().contains(observed));
    assert_eq!(m.events.write(write as i32, b"x", 1), Ok(1));
    m.poll_runnable(&mut regs).unwrap();
    assert_eq!(regs.rax, 1);
    assert!(!m.startup_activity().to_string().contains(" interests="));
    assert_eq!(m.event_syscall(7, [0, 0, 60000, 0, 0, 0]), Ok(0));
    assert!(m.startup_activity().to_string().contains(" interests=0/0/0/0/0/0 "));
}

fn endpoints(m: &mut Machine<'_>, p: u64) -> (u64, u64, i32, i32) {
    assert_eq!(m.event_syscall(22, [p, 0, 0, 0, 0, 0]), Ok(0));
    let pipe = m.vm.word(p).unwrap();
    let (read, write) = (pipe & 0xffff_ffff, pipe >> 32);
    let r = m.files(32, [read, 0, 0, 0, 0, 0]).unwrap() as i32;
    let w = m.files(32, [write, 0, 0, 0, 0, 0]).unwrap() as i32;
    (read, write, r, w)
}

fn deliver(m: &mut Machine<'_>, p: u64, ep: u64, flags: u32) {
    probe(m, p, ep, IN, IN);
    assert_eq!(m.event_syscall(232, [ep, p + 40, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.vm.word(p + 40).unwrap() as u32, flags);
    probe(m, p, ep, IN, 0);
}

#[test]
fn pipe_writes_wake_an_edge_even_before_draining_but_preserve_one_shot() {
    for mode in [EDGE, EDGE | ONESHOT] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (read, _, r, w) = endpoints(&mut m, p);
        let ep = queue(&mut m, p, read, mode);
        assert_eq!(m.events.write(w, b"a", 1), Ok(1));
        deliver(&mut m, p, ep, IN);
        assert_eq!(m.events.write(w, b"", 1), Ok(0));
        probe(&mut m, p, ep, IN, 0);
        assert_eq!(m.events.write(w, b"b", 1), Ok(1));
        if mode & ONESHOT != 0 {
            probe(&mut m, p, ep, IN, 0);
            assert_eq!(m.event_syscall(233, [ep, 3, read, p, 0, 0]), Ok(0));
        }
        deliver(&mut m, p, ep, IN);
        assert_eq!(m.events.read(&mut m.vm, r, p + 96, 2), Ok(2));
        assert_eq!(m.vm.word(p + 96), Ok(u16::from_le_bytes(*b"ab").into()));
        assert_eq!(m.events.write(w, b"c", 1), Ok(1));
        probe(&mut m, p, ep, IN, if mode == EDGE { IN } else { 0 });
    }
}

#[test]
fn pipe_reader_and_writer_observe_normal_data_bits_and_new_space_after_a_full_buffer() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let (read, write, r, w) = endpoints(&mut m, p);
    let ep = queue(&mut m, p, read, EDGE | RDNORM);
    let out = queue(&mut m, p, write, EDGE | OUT | WRNORM);
    probe(&mut m, p, write, WRNORM, WRNORM);
    deliver(&mut m, p, out, OUT | WRNORM);
    assert_eq!(m.events.write(w, b"x", 1), Ok(1));
    probe(&mut m, p, read, READ, READ);
    deliver(&mut m, p, ep, READ);
    assert_eq!(m.events.read(&mut m.vm, r, p + 96, 1), Ok(1));
    probe(&mut m, p, out, IN, 0);
    let full = alloc::vec![42; PIPE_SIZE];
    assert_eq!(m.events.write(w, &full, 1), Ok(PIPE_SIZE as u64));
    deliver(&mut m, p, ep, READ);
    assert_eq!(m.events.write(w, b"x", 1), Err(11));
    deliver(&mut m, p, ep, READ);
    assert_eq!(m.events.read(&mut m.vm, r, u64::MAX, 1), Err(14));
    probe(&mut m, p, out, IN, 0);
    assert_eq!(m.events.read(&mut m.vm, r, p + 96, 1), Ok(1));
    probe(&mut m, p, out, IN, 0);
    assert_eq!(m.events.write(w, b"x", 1), Err(11));
    deliver(&mut m, p, ep, READ);
    assert_eq!(m.events.read(&mut m.vm, r, p + 4096, 4095), Ok(4095));
    deliver(&mut m, p, out, OUT | WRNORM);
}
