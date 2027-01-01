//! An ordinary AF_UNIX peer can be the only producer while the main
//! thread sleeps. Test kernel readiness, without a network or host proxy.
use super::*;
use crate::{runtime::Registers, store::Store};

fn pair(m: &mut Machine<'_>, p: u64, kind: u64) -> (u64, u64, i32) {
    assert_eq!(m.network(53, [1, kind, 0, p, 0, 0]), Ok(0));
    let pair = m.vm.word(p).unwrap();
    let (r, w) = (pair & 0xffff_ffff, pair >> 32);
    let alias = m.files(32, [r, 0, 0, 0, 0, 0]).unwrap();
    let writer = m.files(32, [w, 0, 0, 0, 0, 0]).unwrap();
    (r, alias, writer as i32)
}

fn parked(mask: u32) {
    for kind in [1, 2, 5] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut regs = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (r, alias, writer) = pair(&mut m, p, kind);
        let reader = m.tid;
        // The tools scheduler waits synchronously if no thread can run.
        // Keep a writer runnable there, and exercise whole-machine parking
        // on the kernel path where an external wakeup is possible.
        let producer = cfg!(feature = "tools")
            .then(|| m.thread(&regs, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap());
        m.vm.put(p + 32, r | (u64::from(mask) << 32)).unwrap();
        m.vm.put(p + 64, 60).unwrap();
        assert_eq!(m.event_syscall(271, [p + 32, 1, p + 64, 0, 0, 0]), Ok(0));
        m.rotate(&mut regs, false).unwrap();
        if let Some(tid) = producer {
            assert_eq!(m.tid, tid);
            m.yield_thread();
            m.rotate(&mut regs, false).unwrap();
            assert_eq!(m.tid, tid);
        } else {
            assert!(m.scheduler_parked);
            m.poll_runnable(&mut regs).unwrap();
            assert!(m.scheduler_parked);
        }
        assert_eq!(m.vm.word(p + 32).unwrap() >> 48, 0);
        assert_eq!(m.events.write(writer, b"a", 1), Ok(1));
        if producer.is_some() {
            m.yield_thread();
            m.rotate(&mut regs, false).unwrap();
        } else {
            m.poll_runnable(&mut regs).unwrap();
        }
        assert!(!m.scheduler_parked);
        assert_eq!(m.tid, reader);
        assert_eq!(regs.rax, 1);
        assert_eq!(m.vm.word(p + 32).unwrap() >> 48, u64::from(mask));
        assert_eq!(m.files(0, [alias, p + 96, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.vm.word(p + 96), Ok(u64::from(b'a')));
        assert_eq!(m.event_syscall(7, [p + 32, 1, 0, 0, 0, 0]), Ok(0));
    }
}

#[test]
fn an_empty_local_socket_keeps_ppoll_asleep_until_its_peer_writes() {
    parked(IN);
}

#[test]
fn normal_read_interest_wakes_without_consuming_the_first_peer_byte() {
    parked(RDNORM);
    parked(IN | RDNORM);
}

#[test]
fn local_edge_tracks_arrivals_before_drain_and_across_aliased_reads() {
    for kind in [1, 2, 5] {
        for oneshot in [0, ONESHOT] {
            let mut store = Store::new();
            let mut m = Machine::new(&mut store, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let (r, alias, writer) = pair(&mut m, p, kind);
            let ep = m.event_syscall(291, [0; 6]).unwrap();
            m.vm.put(p, u64::from(EDGE | IN | oneshot)).unwrap();
            assert_eq!(m.event_syscall(233, [ep, 1, r, p, 0, 0]), Ok(0));
            let wait = [ep, p + 32, 1, 0, 0, 0];
            assert_eq!(m.event_syscall(232, wait), Ok(0));
            assert_eq!(m.events.write(writer, b"a", 1), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(1));
            assert_eq!(m.network(45, [alias, p + 96, 1, 2, 0, 0]), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(0));
            assert_eq!(m.events.write(writer, b"b", 1), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(u64::from(oneshot == 0)));
            for expected in b"ab" {
                assert_eq!(m.files(0, [alias, p + 96, 1, 0, 0, 0]), Ok(1));
                assert_eq!(m.vm.word(p + 96), Ok(u64::from(*expected)));
            }
            assert_eq!(m.events.write(writer, b"c", 1), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(u64::from(oneshot == 0)));
            assert_eq!(m.event_syscall(233, [ep, 3, r, p, 0, 0]), Ok(0));
            assert_eq!(m.event_syscall(232, wait), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(0));
        }
    }
}

#[test]
fn local_writers_receive_an_edge_on_release_but_not_a_stream_peek_or_partial_read() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let (_, alias, writer) = pair(&mut m, p, 1);
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p, u64::from(EDGE | OUT | WRNORM)).unwrap();
    m.event_syscall(233, [ep, 1, writer as u64, p, 0, 0])
        .unwrap();
    let wait = [ep, p + 32, 1, 0, 0, 0];
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(m.vm.word(p + 32).unwrap() as u32, OUT | WRNORM);
    assert_eq!(m.events.write(writer, b"ab", 1), Ok(2));
    assert_eq!(m.network(45, [alias, p + 96, 2, 2, 0, 0]), Ok(2));
    assert_eq!(m.event_syscall(232, wait), Ok(0));
    assert_eq!(m.files(0, [alias, p + 96, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.event_syscall(232, wait), Ok(0));
    assert_eq!(m.files(0, [alias, p + 96, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(m.vm.word(p + 32).unwrap() as u32, OUT | WRNORM);
}

#[test]
fn local_shutdown_notifies_stream_readers_but_does_not_turn_datagrams_into_eof() {
    for kind in [1, 2, 5] {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (r, alias, writer) = pair(&mut m, p, kind);
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        m.vm.put(p, u64::from(EDGE | IN | RDNORM)).unwrap();
        m.event_syscall(233, [ep, 1, r, p, 0, 0]).unwrap();
        let wait = [ep, p + 32, 1, 0, 0, 0];
        assert_eq!(m.events.write(writer, b"a", 1), Ok(1));
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(m.network(48, [writer as u64, 1, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, wait), Ok(u64::from(kind != 2)));
        let read = [alias, p + 96, 1, 0, 0, 0];
        assert_eq!(m.files(0, read), Ok(1));
        assert_eq!(m.files(0, read), if kind == 2 { Err(11) } else { Ok(0) });
    }
}

#[cfg(all(
    feature = "source-key-proof",
    feature = "source-origin",
    not(feature = "tools")
))]
#[test]
fn a_real_wayland_sync_reply_wakes_only_the_named_socket_of_a_three_source_ppoll() {
    use alloc::string::ToString;
    let mut store = Store::new();
    let mut env = crate::runtime::environment(&mut store);
    let mut m = Machine::new(&mut store, false);
    let mut regs = Registers::default();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.start_display(&mut env).unwrap();
    let address = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, address).unwrap();
    let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
    m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
        .unwrap();
    m.service_display();
    let counter = m.event_syscall(290, [0; 6]).unwrap();
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap() & 0xffff_ffff;
    for (i, (file, mask)) in [(counter, IN), (pipe, IN), (fd, RDNORM)]
        .into_iter()
        .enumerate()
    {
        m.vm.put(p + 32 + 8 * i as u64, file | (u64::from(mask) << 32))
            .unwrap();
    }
    m.vm.put(p + 64, 60).unwrap();
    // wl_display.sync with callback object 2. Drive the actual display
    // pump only after the main thread has gone to sleep.
    m.vm.put(p + 96, 1 | (12 << 48)).unwrap();
    m.vm.put(p + 104, 2).unwrap();
    assert_eq!(m.files(1, [fd, p + 96, 12, 0, 0, 0]), Ok(12));
    assert_eq!(m.event_syscall(271, [p + 32, 3, p + 64, 0, 0, 0]), Ok(0));
    m.rotate(&mut regs, false).unwrap();
    assert!(m.scheduler_parked);
    let report = m.startup_activity().to_string();
    assert!(report.contains(" interests=3/515/515/0/512/1"));
    assert!(!report.contains("wayland-0"));
    m.service_display();
    m.poll_runnable(&mut regs).unwrap();
    assert!(!m.scheduler_parked);
    assert_eq!(regs.rax, 1);
    assert_eq!(m.vm.word(p + 32).unwrap() >> 48, 0);
    assert_eq!(m.vm.word(p + 40).unwrap() >> 48, 0);
    assert_eq!(m.vm.word(p + 48).unwrap() >> 48, u64::from(RDNORM));
    assert_eq!(m.files(0, [fd, p + 128, 24, 0, 0, 0]), Ok(24));
    assert_eq!(m.vm.word(p + 128), Ok(2 | (12 << 48)));
    assert_eq!(m.vm.word(p + 140), Ok(1 | (1 << 32) | (12 << 48)));
}

#[test]
fn a_matching_edge_reports_all_requested_bits_that_are_currently_ready() {
    for kind in [1, 2, 5] {
        for selected in [IN | OUT, RDNORM | WRNORM, IN | RDNORM | OUT | WRNORM, OUT] {
            let mut store = Store::new();
            let mut m = Machine::new(&mut store, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let (r, alias, writer) = pair(&mut m, p, kind);
            let ep = m.event_syscall(291, [0; 6]).unwrap();
            m.vm.put(p, u64::from(EDGE | selected)).unwrap();
            m.event_syscall(233, [ep, 1, r, p, 0, 0]).unwrap();
            let wait = [ep, p + 32, 1, 0, 0, 0];
            assert_eq!(m.event_syscall(232, wait), Ok(1));
            assert_eq!(m.vm.word(p + 32).unwrap() as u32, selected & (OUT | WRNORM));
            assert_eq!(m.events.write(writer, b"x", 1), Ok(1));
            if selected == OUT {
                // An unrequested read edge cannot wake a writer.
                assert_eq!(m.event_syscall(232, wait), Ok(0));
            } else {
                assert_eq!(m.event_syscall(232, wait), Ok(1));
                assert_eq!(m.vm.word(p + 32).unwrap() as u32, selected);
            }
            assert_eq!(m.event_syscall(232, wait), Ok(0));
            assert_eq!(m.events.write(alias as i32, b"y", 1), Ok(1));
            assert_eq!(m.files(0, [writer as u64, p + 96, 1, 0, 0, 0]), Ok(1));
            assert_eq!(m.event_syscall(232, wait), Ok(1));
            assert_eq!(m.vm.word(p + 32).unwrap() as u32, selected);
            assert_eq!(m.event_syscall(232, wait), Ok(0));
        }
    }
}

#[test]
fn eventfd_combined_interest_keeps_write_ready_on_a_read_edge() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = m.event_syscall(290, [0, 0x80800, 0, 0, 0, 0]).unwrap();
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p, u64::from(EDGE | IN | OUT)).unwrap();
    m.event_syscall(233, [ep, 1, fd, p, 0, 0]).unwrap();
    let wait = [ep, p + 32, 1, 0, 0, 0];
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(m.vm.word(p + 32).unwrap() as u32, OUT);
    for _ in 0..2 {
        assert_eq!(m.events.write(fd as i32, &1u64.to_le_bytes(), 1), Ok(8));
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(m.vm.word(p + 32).unwrap() as u32, IN | OUT);
        assert_eq!(m.event_syscall(232, wait), Ok(0));
    }
    assert_eq!(m.files(0, [fd, p + 96, 8, 0, 0, 0]), Ok(8));
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(m.vm.word(p + 32).unwrap() as u32, OUT);
    assert_eq!(m.event_syscall(232, wait), Ok(0));
}

#[test]
fn masks_and_wakeup_counters_follow_both_ends_of_one_stream() {
    let mut store = Store::new();
    let mut m = Machine::new(&mut store, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let (r, alias, writer) = pair(&mut m, p, 1);
    let reader = r as i32;
    let read = IN | RDNORM;
    let write = OUT | WRNORM;
    let sample = |m: &Machine<'_>, fd| {
        let source = m.events.0.get(&fd).unwrap();
        let snapshot = source.readiness();
        assert_eq!(source.ready(), snapshot.0);
        snapshot
    };
    assert_eq!(sample(&m, reader), (write, (0, 0)));
    assert_eq!(m.events.write(writer, b"ab", 1), Ok(2));
    assert_eq!(sample(&m, reader), (read | write, (1, 0)));
    assert_eq!(sample(&m, alias as i32), sample(&m, reader));
    assert_eq!(m.events.write(reader, b"x", 1), Ok(1));
    assert_eq!(m.files(0, [alias, p, 1, 0, 0, 0]), Ok(1));
    assert_eq!(sample(&m, writer), (read | write, (1, 0)));
    assert_eq!(m.files(0, [alias, p, 1, 0, 0, 0]), Ok(1));
    assert_eq!(sample(&m, writer), (read | write, (1, 1)));
    assert_eq!(sample(&m, reader), (write, (1, 0)));
    assert_eq!(m.network(48, [alias, 1, 0, 0, 0, 0]), Ok(0));
    assert_eq!(sample(&m, writer), (read | write | 0x2000, (2, 1)));
    assert_eq!(m.files(3, [alias, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(3, [r, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(sample(&m, writer), (read | write | 0x2000 | HUP, (2, 0)));
}
