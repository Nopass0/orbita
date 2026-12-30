//! Exercise the real FIFO against wl_surface and the private socket.
use super::super::super::paint::ENABLED;
use super::*;

// A complete configure is queued on the server, but nothing has been read.
fn request(m: &mut Machine<'_>, stream: &Local) -> usize {
    send(stream, &[Word(2)], 1, 1);
    for (name, class, version, id) in [(1, "wl_compositor", 4, 3), (5, "xdg_wm_base", 1, 5)] {
        send(
            stream,
            &[Word(name), Text(class), Word(version), Word(id)],
            2,
            0,
        );
    }
    send(stream, &[Word(7)], 3, 0);
    send(stream, &[Word(8), Word(7)], 5, 2);
    send(stream, &[Word(9)], 8, 1);
    send(stream, &[], 7, 6);
    m.service_display();
    let mut bytes = [0; 4096];
    let n = stream.recv(&mut bytes, true).unwrap();
    let mut last = Vec::new();
    event(&mut last, 8, 0, &[Word(1)]).unwrap();
    assert!(bytes[..n].ends_with(&last));
    n
}

fn fifo(m: &mut Machine<'_>, r: &mut Registers, tid: u64) {
    let before = turns(m);
    assert_eq!(m.tid, 1);
    for expected in [tid, 1] {
        m.rotate(r, true).unwrap();
        assert_eq!((m.tid, turns(m)), (expected, before));
    }
}

#[test]
fn peek_and_short_reads_do_not_release_a_turn_and_only_one_tick_is_added() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    let n = request(&mut m, &stream);
    fifo(&mut m, &mut r, tid);
    let mut buf = [0; 4096];
    assert_eq!(stream.recv(&mut buf[..n - 1], false), Ok(n - 1));
    fifo(&mut m, &mut r, tid);
    assert_eq!(stream.recv(&mut buf, true), Ok(1));
    fifo(&mut m, &mut r, tid);
    assert_eq!(stream.recv(&mut buf, false), Ok(1));
    if !ENABLED {
        fifo(&mut m, &mut r, tid);
        return;
    }
    for grant in 1..=16 {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (1, grant));
        // A successful syscall in the middle does not create a third tick.
        m.rotate(&mut r, false).unwrap();
        fifo(&mut m, &mut r, tid);
    }
    fifo(&mut m, &mut r, tid);
}

#[test]
fn first_buffer_ends_the_hint_even_before_the_desktop_dequeues_it() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    begin(&mut m, &stream);
    send(&stream, &[Word(1)], 8, 4);
    send(&stream, &[], 7, 6);
    m.service_display();
    if ENABLED {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (1, 1));
        fifo(&mut m, &mut r, tid);
    }
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let (fd, _) = shared(&mut m, p);
    let mut create = Vec::new();
    event(&mut create, 4, 0, &[Word(10), Word(8192)]).unwrap();
    stream
        .enqueue(&create, vec![m.capture(fd as i32).unwrap()], 1)
        .unwrap();
    send(&stream, &[11, 0, 6, 4, 32, 0].map(Word), 10, 0);
    send(&stream, &[11, 0, 0].map(Word), 7, 1);
    send(&stream, &[], 7, 6);
    m.service_display();
    let display = m.display.as_mut().unwrap();
    let stats = display.frame.metrics.as_ref().unwrap();
    assert_eq!((stats.commits, stats.errors), (1, 0));
    assert!(display.clients[0].paint.is_none());
    fifo(&mut m, &mut r, tid);
}

#[test]
fn destroy_or_detach_cancels_even_if_the_client_reuses_the_same_id() {
    for detach in [false, true] {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        begin(&mut m, &stream);
        if detach {
            send(&stream, &[0, 0, 0].map(Word), 7, 1);
            send(&stream, &[], 7, 6);
        } else {
            send(&stream, &[], 9, 0);
            assert!(!output(&mut m, &stream).is_empty());
            send(&stream, &[Word(9)], 8, 1);
        }
        send(&stream, &[], 7, 6);
        assert!(!output(&mut m, &stream).is_empty());
        assert_eq!(
            m.display
                .as_ref()
                .unwrap()
                .frame
                .metrics
                .as_ref()
                .unwrap()
                .errors,
            0
        );
        fifo(&mut m, &mut r, tid);
    }
}

#[test]
fn a_sibling_socket_cannot_satisfy_the_read_or_take_over_an_unspent_hint() {
    let mut fs = Store::new();
    let (mut m, first, mut r, tid) = launch(&mut fs);
    let n = request(&mut m, &first);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let second = connect(&mut m, p).unwrap();
    begin(&mut m, &second);
    fifo(&mut m, &mut r, tid);
    assert_eq!(first.recv(&mut [0; 4096], false), Ok(n));
    if ENABLED {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (1, 1));
        fifo(&mut m, &mut r, tid);
    }
    drop(first);
    fifo(&mut m, &mut r, tid);
    m.service_display();
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    fifo(&mut m, &mut r, tid);
}

#[test]
fn expired_slices_signals_and_voluntary_yields_keep_priority() {
    for case in 0..4 {
        let mut fs = Store::new();
        let (mut m, stream, mut r, tid) = launch(&mut fs);
        begin(&mut m, &stream);
        match case {
            0 => m.yield_thread(),
            1 => {
                m.tasks.notify(tid, 1 << 9);
            }
            2 => m.display.as_mut().unwrap().interactive = false,
            _ => m.slice_deadline = Some(Instant::now()),
        }
        m.rotate(&mut r, true).unwrap();
        if case == 3 {
            assert!(m.scheduler_parked);
            m.slice_deadline = None;
            m.poll_runnable(&mut r).unwrap();
        }
        assert_eq!((m.tid, turns(&m)), (tid, 0));
    }
}

#[test]
fn painting_never_replenishes_the_display_wide_budget() {
    let mut fs = Store::new();
    let (mut m, stream, mut r, tid) = launch(&mut fs);
    m.display
        .as_mut()
        .unwrap()
        .frame
        .metrics
        .as_mut()
        .unwrap()
        .leader_turns = 511;
    begin(&mut m, &stream);
    if ENABLED {
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, turns(&m)), (1, 512));
        fifo(&mut m, &mut r, tid);
    }
    fifo(&mut m, &mut r, tid);
}
