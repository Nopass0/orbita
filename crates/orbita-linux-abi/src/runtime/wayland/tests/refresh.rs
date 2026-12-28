//! Advance the display clock explicitly. No test depends on host scheduling.
use super::*;
use crate::context::Registers;

// An exact second, 296 ms before the callback timestamp wraps.
const BASE: u64 = 4_294_967_000;

fn pump(m: &mut Machine<'_>, ms: u64) {
    let mut cx = Pixels {
        fs: &m.fs,
        memory: &m.vm,
        family: &m.family,
        locks: &mut m.locks,
    };
    m.display
        .as_mut()
        .unwrap()
        .pump_with(&mut cx, false, || BASE + ms);
}

fn read(stream: &Local) -> Vec<u8> {
    let mut data = vec![0; 4096];
    match stream.recv(&mut data, false) {
        Ok(n) => data.truncate(n),
        Err(11) => data.clear(),
        Err(code) => panic!("read failed: {code}"),
    }
    data
}

fn callbacks(ms: u64, ids: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &id in ids {
        event(&mut bytes, id, 0, &[Word((BASE + ms) as u32)]).unwrap();
        event(&mut bytes, 1, 1, &[Word(id)]).unwrap();
    }
    bytes
}

fn submit(stream: &Local, id: u32) {
    send(stream, &[Word(id)], 7, 3);
    send(stream, &[], 7, 6);
}

fn mapped(fs: &mut Store) -> (Machine<'_>, Local) {
    let (mut m, stream, _) = damage::setup(fs);
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    send(&stream, &[], 7, 6);
    pump(&mut m, 0);
    assert!(!read(&stream).is_empty());
    (m, stream)
}

#[test]
fn first_snapshot_release_and_sync_are_immediate_while_frame_requests_wait() {
    let mut fs = Store::new();
    let (mut m, stream, _) = damage::setup(&mut fs);
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    submit(&stream, 20);
    send(&stream, &[Word(21)], 1, 0);
    pump(&mut m, 0);
    let mut expected = Vec::new();
    event(&mut expected, 7, 0, &[Word(6)]).unwrap();
    event(&mut expected, 11, 0, &[]).unwrap();
    event(&mut expected, 21, 0, &[Word(2)]).unwrap();
    event(&mut expected, 1, 1, &[Word(21)]).unwrap();
    assert_eq!(read(&stream), expected);
    let d = m.display.as_mut().unwrap();
    let image = d.frame.take_window(&mut None).unwrap();
    assert_eq!(image.dimensions(), (6, 4));
    d.frame.recycle_window(image);
    send(&stream, &[Word(13), Word(0), Word(0)], 7, 1);
    submit(&stream, 22);
    submit(&stream, 23);
    send(&stream, &[Word(24)], 7, 3); // still awaiting commit
    pump(&mut m, 16);
    expected.clear();
    event(&mut expected, 13, 0, &[]).unwrap();
    assert_eq!(read(&stream), expected);
    pump(&mut m, 17);
    assert_eq!(read(&stream), callbacks(17, &[20, 22, 23]));
    pump(&mut m, 34);
    assert!(read(&stream).is_empty());
    send(&stream, &[], 7, 6);
    pump(&mut m, 49);
    assert!(read(&stream).is_empty());
    pump(&mut m, 50);
    assert_eq!(read(&stream), callbacks(50, &[24]));
}

#[test]
fn parked_poll_wakes_for_frame_done_without_guest_io() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    m.display.as_mut().unwrap().interactive = true;
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let name = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, name).unwrap();
    let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
    m.network(42, [fd, p, name.len() as u64, 0, 0, 0]).unwrap();
    let socket = m.events.socket(fd as i32).unwrap();
    {
        let socket = socket.borrow();
        let stream = socket.pair().unwrap();
        begin(&mut m, stream);
        send(stream, &[Word(1)], 8, 4);
        let client = &mut m.display.as_mut().unwrap().clients[0];
        let Some(Object::Surface(surface)) = client.objects.get_mut(&7) else {
            panic!()
        };
        surface.owner = Some(Rc::new((6, 4)));
        submit(stream, 20);
        pump(&mut m, 1);
    }
    m.vm.put(p, fd | (1 << 32)).unwrap(); // pollfd requesting POLLIN
    assert_eq!(m.event_syscall(7, [p, 1, u64::MAX, 0, 0, 0]), Ok(0));
    let mut regs = Registers::default();
    m.rotate(&mut regs, false).unwrap();
    assert!(m.scheduler_parked);
    pump(&mut m, 16);
    m.poll_runnable(&mut regs).unwrap();
    assert!(m.scheduler_parked);
    pump(&mut m, 17);
    m.poll_runnable(&mut regs).unwrap();
    assert!(!m.scheduler_parked);
    assert_eq!(regs.rax, 1);
    assert_eq!(m.vm.word(p).unwrap() >> 48, 1);
    assert_eq!(read(socket.borrow().pair().unwrap()), callbacks(17, &[20]));
}

#[test]
fn input_and_window_commands_do_not_wait_for_the_next_refresh() {
    let mut fs = Store::new();
    let (mut m, stream) = mapped(&mut fs);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(30)],
        2,
        0,
    );
    send(&stream, &[Word(31)], 30, 0);
    submit(&stream, 20);
    pump(&mut m, 1);
    assert!(!read(&stream).is_empty()); // wl_seat.capabilities
    let display = m.display.as_mut().unwrap();
    let mut owner = None;
    let _frame = display.frame.take_window(&mut owner).unwrap();
    let owner = owner.unwrap();
    assert!(display.click(&owner, 1, 1).unwrap());
    send(&stream, &[], 9, 9); // xdg_toplevel.set_maximized
    pump(&mut m, 2);
    let mut buttons = 0;
    let bytes = read(&stream);
    let mut rest = bytes.as_slice();
    while let Some((r, n)) = Request::read(rest).unwrap() {
        assert_eq!(r.id, 31);
        buttons += usize::from(r.opcode == 3);
        rest = &rest[n..];
    }
    assert_eq!(buttons, 2);
    let display = m.display.as_mut().unwrap();
    let update = display.update(&owner, None).unwrap().unwrap();
    assert_eq!(
        update.command,
        Some(orbita_abi::window::WindowAction::Maximize)
    );
    pump(&mut m, 17);
    assert_eq!(read(&stream), callbacks(17, &[20]));
}

#[test]
fn late_refresh_crosses_the_wire_timestamp_wrap_without_sending_catch_up_frames() {
    let mut fs = Store::new();
    let (mut m, stream) = mapped(&mut fs);
    submit(&stream, 20);
    pump(&mut m, 295);
    pump(&mut m, 296);
    assert!(read(&stream).is_empty());
    submit(&stream, 21);
    pump(&mut m, 420);
    assert_eq!(read(&stream), callbacks(420, &[20]));
    pump(&mut m, 421);
    assert!(read(&stream).is_empty());
    pump(&mut m, 434);
    assert_eq!(read(&stream), callbacks(434, &[21]));
}

#[test]
fn blocked_callback_retries_once_with_its_original_timestamp() {
    use crate::runtime::unix::MAX_QUEUED;

    let mut fs = Store::new();
    let (mut m, stream) = mapped(&mut fs);
    submit(&stream, 20);
    pump(&mut m, 1);
    let mut bytes = vec![0; MAX_QUEUED];
    let client = &m.display.as_ref().unwrap().clients[0];
    assert_eq!(
        client.socket.enqueue(&bytes, vec![], 1),
        Ok(MAX_QUEUED as u64)
    );
    pump(&mut m, 17);
    pump(&mut m, 34);
    assert_eq!(stream.recv(&mut bytes, false), Ok(MAX_QUEUED));
    pump(&mut m, 50);
    assert_eq!(read(&stream), callbacks(17, &[20]));
    pump(&mut m, 67);
    assert!(read(&stream).is_empty());
}

#[test]
fn detach_completes_in_order_and_destroy_retires_callbacks_before_id_reuse() {
    let mut fs = Store::new();
    let (mut m, stream) = mapped(&mut fs);
    submit(&stream, 20);
    pump(&mut m, 1);
    send(&stream, &[Word(0), Word(0), Word(0)], 7, 1);
    submit(&stream, 21);
    pump(&mut m, 2);
    let mut detached = Vec::new();
    event(&mut detached, 7, 1, &[Word(6)]).unwrap();
    detached.extend(callbacks(2, &[20, 21]));
    assert_eq!(read(&stream), detached);
    pump(&mut m, 17);
    assert!(read(&stream).is_empty());

    let mut fs = Store::new();
    let (mut m, stream) = mapped(&mut fs);
    submit(&stream, 20);
    send(&stream, &[Word(21)], 7, 3);
    for id in [9, 8, 7] {
        send(&stream, &[], id, 0);
    }
    pump(&mut m, 1);
    let mut retired = Vec::new();
    event(&mut retired, 7, 1, &[Word(6)]).unwrap();
    for id in [9, 8, 20, 21, 7] {
        event(&mut retired, 1, 1, &[Word(id)]).unwrap();
    }
    assert_eq!(read(&stream), retired);
    send(&stream, &[Word(7)], 3, 0);
    send(&stream, &[Word(20)], 7, 3);
    pump(&mut m, 34);
    assert!(read(&stream).is_empty());
    assert!(matches!(
        m.display.as_ref().unwrap().clients[0].objects.get(&20),
        Some(Object::Callback)
    ));
}
