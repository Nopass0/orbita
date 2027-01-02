use super::*;
use crate::runtime::unix::MAX_QUEUED;
use orbita_abi::window::{CanvasInput, CanvasKey};

#[cfg(feature = "source-origin")]
mod selection;
mod stream;

#[test]
fn interactive_activation_at_first_configure_is_independent_of_decoration_mode() {
    for (interactive, keyboard, decoration) in [
        (false, false, false),
        (false, true, false),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let mut fs = Store::new();
        let (mut m, stream, _) = connected(&mut fs);
        if keyboard {
            m.enable_display_keyboard().unwrap();
        }
        let display = m.display.as_mut().unwrap();
        assert!(!display.client_frame);
        display.interactive = interactive;
        // Decode the complete top-level array, negotiated decoration,
        // dimensions and following xdg_surface serial on the wire.
        check_configure(&mut m, &stream, decoration, interactive && keyboard);
        let display = m.display.as_ref().unwrap();
        assert_eq!(display.clients.len(), 1);
        assert!(!display.clients[0].objects.values().any(|obj| matches!(obj, Object::Keyboard(_))));
    }
}

fn setup(fs: &mut Store) -> (Machine<'_>, Local, Rc<(u32, u32)>, u64) {
    let (mut m, stream, p) = connected(fs);
    m.enable_display_keyboard().unwrap();
    assert!(m.enable_display_keyboard().is_err());
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.client_frame = true;
    configure(&mut m, &stream, true);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
        2,
        0,
    );
    send(&stream, &[Word(13)], 12, 1);
    read_seat(&mut m, &stream);
    let owner = Rc::new((640, 480));
    let client = &mut m.display.as_mut().unwrap().clients[0];
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else {
        panic!()
    };
    s.owner = Some(owner.clone());
    (m, stream, owner, p)
}

fn read_seat(m: &mut Machine<'_>, stream: &Local) {
    m.service_display();
    // Read just the seat capabilities and name. A larger ordinary read
    // would also consume the first keyboard packet and discard its fd.
    let mut response = [0; 32];
    assert_eq!(stream.recv(&mut response, false), Ok(response.len()));
    let (mut r, n) = Request::read(&response).unwrap().unwrap();
    assert_eq!((r.id, r.opcode, r.word()), (12, 0, Ok(3)));
    r.done().unwrap();
    let (mut name, tail) = Request::read(&response[n..]).unwrap().unwrap();
    assert_eq!((name.id, name.opcode, name.string()), (12, 1, Ok("orbita")));
    name.done().unwrap();
    assert_eq!(n + tail, response.len());
}

fn receive(m: &mut Machine<'_>, stream: &Local, id: u32) -> u64 {
    let mut buf = [0; 512];
    let (n, mut files) = stream.receive_service(&mut buf).unwrap();
    assert_eq!(files.len(), 1);
    let (mut r, len) = Request::read(&buf[..n]).unwrap().unwrap();
    assert_eq!(
        (r.id, r.opcode, r.word(), r.word()),
        (id, 0, Ok(1), Ok(keymap::build().len() as u32))
    );
    r.done().unwrap();
    let (mut r, rest) = Request::read(&buf[len..n]).unwrap().unwrap();
    assert_eq!((r.id, r.opcode, r.word(), r.word()), (id, 5, Ok(0), Ok(0)));
    r.done().unwrap();
    assert_eq!(n, len + rest);
    let file = files.pop().unwrap().into_display_file().unwrap();
    assert_eq!(file.status() & 3, 0);
    assert!(file.current_path().starts_with('\0'));
    m.add(file, 3).unwrap()
}

fn words(bytes: &[u8]) -> Vec<(u16, Vec<u32>)> {
    let mut data = bytes;
    let mut events = Vec::new();
    while let Some((mut r, len)) = Request::read(data).unwrap() {
        assert_eq!(r.id, 13);
        assert!(r.word().unwrap() > 0);
        let mut args = Vec::new();
        while let Ok(word) = r.word() {
            args.push(word);
        }
        r.done().unwrap();
        events.push((r.opcode, args));
        data = &data[len..];
    }
    assert!(data.is_empty());
    events
}

#[cfg(feature = "source-key-proof")]
#[test]
fn the_probe_never_focuses_a_surface_or_counts_an_unrelated_keyboard() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    let display = m.display.as_mut().unwrap();
    assert_eq!(display.keyboard_target(&owner), (true, true));
    assert_eq!(display.keyboard_target(&Rc::new(*owner)), (false, false));
    display.interactive = false;
    assert_eq!(display.keyboard_target(&owner), (true, false));
    display.interactive = true;
    assert!(output(&mut m, &stream).is_empty());
    send(&stream, &[], 13, 0);
    let _ = output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    assert_eq!(display.keyboard_target(&owner), (true, false));
    assert!(!display.keyboard(&owner, CanvasInput::Text('a')).unwrap());
    let Some(Object::Surface(surface)) = display.clients[0].objects.get_mut(&7) else {
        panic!();
    };
    surface.owner = None;
    assert_eq!(display.keyboard_target(&owner), (false, false));
    assert!(output(&mut m, &stream).is_empty());
}

#[test]
fn shared_map_is_sealed_readable_after_close_and_independently_positioned() {
    let mut fs = Store::new();
    let (mut m, stream, _, p) = setup(&mut fs);
    let a = receive(&mut m, &stream, 13);
    send(&stream, &[Word(14)], 12, 1);
    m.service_display();
    let b = receive(&mut m, &stream, 14);
    for fd in [a, b] {
        assert_eq!(m.files(0, [fd, p, 10, 0, 0, 0]), Ok(10));
        assert_eq!(m.vm.read(p, 10).unwrap(), b"xkb_keymap");
        assert!(m.files(1, [fd, p, 10, 0, 0, 0]).is_err());
        assert!(m.files(77, [fd, 0, 0, 0, 0, 0]).is_err());
        assert!(m.mmap([0, 4096, 3, 1, fd, 0]).is_err());
        assert_eq!(m.files(72, [fd, 1034, 0, 0, 0, 0]), Ok(47));
    }
    assert!(m.fs.file("/memfd:orbita-xkb").is_err());
    let expected = keymap::build();
    let address = m.mmap([0, expected.len() as u64, 1, 2, a, 0]).unwrap();
    let shared = m.mmap([0, expected.len() as u64, 1, 1, b, 0]).unwrap();
    for fd in [a, b] {
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!(m.vm.read(address, expected.len()).unwrap(), expected);
    assert_eq!(m.vm.read(shared, expected.len()).unwrap(), expected);
}

#[test]
fn leaving_the_address_bar_retains_keyboard_focus_without_a_second_enter() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    send(&stream, &[Word(14)], 12, 0);
    output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    display.focus_keys(&owner).unwrap();
    assert!(display.pointer(&owner, 30, 40, pointer::Input::Move).unwrap());
    output(&mut m, &stream);
    m.display.as_mut().unwrap().pointer_leave(&owner).unwrap();
    let departure = output(&mut m, &stream);
    let (r, n) = Request::read(&departure).unwrap().unwrap();
    assert_eq!((r.id, r.opcode, n), (14, 1, departure.len()));
    assert!(m.display.as_mut().unwrap().keyboard(&owner, CanvasInput::Text('a')).unwrap());
    let events = words(&output(&mut m, &stream));
    assert!(events.iter().any(|(opcode, _)| *opcode == 3));
    assert!(!events.iter().any(|(opcode, _)| matches!(opcode, 1 | 2)));
}

#[test]
fn one_press_release_per_stroke_and_modifiers_clear_on_the_presented_surface_only() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    let display = m.display.as_mut().unwrap();
    assert!(
        !display
            .keyboard(&Rc::new(*owner), CanvasInput::Text('a'))
            .unwrap()
    );
    assert!(!display.keyboard(&owner, CanvasInput::Text('🪐')).unwrap());
    display.focus_keys(&owner).unwrap();
    display.focus_keys(&owner).unwrap();
    for key in [
        CanvasInput::Text('Ё'),
        CanvasInput::Text('7'),
        CanvasInput::Key {
            key: CanvasKey::Letter('c'),
            ctrl: true,
            shift: false,
        },
        CanvasInput::Key {
            key: CanvasKey::Backspace,
            ctrl: false,
            shift: false,
        },
    ] {
        assert!(display.keyboard(&owner, key).unwrap());
    }
    let events = words(&output(&mut m, &stream));
    assert_eq!(events[0], (1, vec![7, 0]));
    let modifiers: Vec<_> = events
        .iter()
        .filter(|(op, _)| *op == 4)
        .map(|(_, a)| a[0])
        .collect();
    assert_eq!(modifiers, [0, 1, 0, 4, 0]);
    let presses: Vec<_> = events
        .iter()
        .filter(|(op, _)| *op == 3)
        .map(|(_, a)| (a[1], a[2]))
        .collect();
    assert_eq!(
        presses,
        [
            (128, 1),
            (128, 0),
            (8, 1),
            (8, 0),
            (46, 1),
            (46, 0),
            (14, 1),
            (14, 0)
        ]
    );
    assert_eq!(events.len(), 14);
    let client = &mut m.display.as_mut().unwrap().clients[0];
    let new_owner = Rc::new((700, 500));
    client.resize_focus(&owner, &new_owner);
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else {
        panic!()
    };
    s.owner = Some(new_owner.clone());
    let display = m.display.as_mut().unwrap();
    assert!(!display.keyboard(&owner, CanvasInput::Text('a')).unwrap());
    display.focus_keys(&new_owner).unwrap();
    let client = &mut display.clients[0];
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else {
        panic!()
    };
    s.owner = None;
    client.unfocus(7, &new_owner).unwrap();
    assert!(
        !display
            .keyboard(&new_owner, CanvasInput::Text('a'))
            .unwrap()
    );
    assert_eq!(words(&output(&mut m, &stream)), [(2, vec![7])]);
    send(&stream, &[], 13, 0);
    let _ = output(&mut m, &stream);
    let Some(Object::Surface(s)) = m.display.as_mut().unwrap().clients[0].objects.get_mut(&7)
    else {
        panic!()
    };
    s.owner = Some(new_owner.clone());
    assert!(
        !m.display
            .as_mut()
            .unwrap()
            .keyboard(&new_owner, CanvasInput::Text('5'))
            .unwrap()
    );
}

#[test]
fn a_late_keyboard_enters_the_presented_surface_without_input_and_never_a_reused_id() {
    let mut fs = Store::new();
    let (mut m, stream, first, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    send(&stream, &[], 13, 0);
    let _ = output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    display.focus_keys(&first).unwrap(); // No wl_keyboard yet.
    let owner = Rc::new((800, 500));
    let client = &mut display.clients[0];
    client.resize_focus(&first, &owner);
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else { panic!() };
    s.owner = Some(owner.clone());

    send(&stream, &[Word(13)], 12, 1);
    m.service_display();
    let mut buf = [0; 512];
    let (n, files) = stream.receive_service(&mut buf).unwrap();
    assert_eq!(files.len(), 1);
    let (mut keymap, start) = Request::read(&buf[..n]).unwrap().unwrap();
    assert_eq!((keymap.id, keymap.opcode, keymap.word()), (13, 0, Ok(1)));
    assert_eq!(keymap.word(), Ok(keymap::build().len() as u32));
    let (repeat, length) = Request::read(&buf[start..n]).unwrap().unwrap();
    assert_eq!((repeat.id, repeat.opcode), (13, 5));
    assert_eq!(words(&buf[start + length..n]), [(1, vec![7, 0]), (4, vec![0; 4])]);
    let display = m.display.as_mut().unwrap();
    assert!(display.keyboard(&owner, CanvasInput::Text('q')).unwrap());
    let events = words(&output(&mut m, &stream));
    assert_eq!(events.iter().map(|(op, _)| *op).collect::<Vec<_>>(), [3, 3]);
    let client = &mut m.display.as_mut().unwrap().clients[0];
    client.unfocus(7, &owner).unwrap();
    assert_eq!(words(&output(&mut m, &stream)), [(2, vec![7])]);
    send(&stream, &[], 13, 0);
    let _ = output(&mut m, &stream);
    let client = &mut m.display.as_mut().unwrap().clients[0];
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else { panic!() };
    s.owner = Some(Rc::new(*owner));
    send(&stream, &[Word(13)], 12, 1);
    m.service_display();
    let _ = receive(&mut m, &stream, 13); // Map and repeat only.
    assert!(output(&mut m, &stream).is_empty());
}

#[cfg(feature = "source-key-proof")]
#[test]
fn first_key_read_needs_the_same_surface_a_complete_read_and_no_second_stroke() {
    for prior in [false, true] {
        let mut fs = Store::new();
        let (mut m, stream, owner, _) = setup(&mut fs);
        let _ = receive(&mut m, &stream, 13);
        let other = Rc::new(*owner);
        let input = CanvasInput::Key {
            key: CanvasKey::Letter('l'),
            ctrl: true,
            shift: false,
        };
        let display = m.display.as_mut().unwrap();
        if prior {
            display.focus_keys(&owner).unwrap();
        }
        assert_eq!(display.frame.keys.first_read(&owner), None);
        assert!(display.keyboard(&owner, input).unwrap());
        assert_eq!(display.frame.keys.first_read(&owner), None);
        m.service_display();
        let mut data = [0; 512];
        let n = stream.recv(&mut data, true).unwrap();
        assert!(n > 1);
        let keys = &m.display.as_ref().unwrap().frame.keys;
        assert_eq!(keys.first_read(&owner), None);
        assert_eq!(stream.recv(&mut data[..n-1], false), Ok(n-1));
        assert_eq!(keys.first_read(&owner), None);
        assert_eq!(stream.recv(&mut data[..1], false), Ok(1));
        assert_eq!(keys.first_read(&other), None);
        assert_eq!(keys.first_read(&owner), Some(prior));
        let display = m.display.as_mut().unwrap();
        assert!(display.keyboard(&owner, input).unwrap());
        assert_eq!(display.frame.keys.first_read(&owner), None);
        assert_eq!(display.frame.keys.report(&owner), (3, prior, false));
        assert!(!output(&mut m, &stream).is_empty());
        assert_eq!(m.display.as_ref().unwrap().frame.keys.first_read(&owner), None);
    }
}

#[cfg(feature = "source-key-proof")]
#[test]
fn key_receipts_require_a_full_non_peeking_read_and_a_later_same_surface_commit() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    let other = Rc::new(*owner);
    let input = CanvasInput::Text('a');
    let display = m.display.as_mut().unwrap();
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (0, false, false));
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (1, false, false));
    m.service_display();
    let mut bytes = [0; 512];
    let n = stream.recv(&mut bytes, true).unwrap();
    assert!(n > 1);
    assert_eq!(stream.recv(&mut bytes[..n-1], false), Ok(n-1));
    let display = m.display.as_mut().unwrap();
    display.frame.keys.committed(Some(&owner));
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (2, true, false));
    assert!(!output(&mut m, &stream).is_empty());
    let display = m.display.as_mut().unwrap();
    display.frame.keys.committed(Some(&other));
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (3, true, false));
    assert!(!output(&mut m, &stream).is_empty());
    let display = m.display.as_mut().unwrap();
    display.frame.keys.committed(Some(&owner));
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (3, true, true));
    assert_eq!(display.frame.keys.report(&other), (0, false, false));
    assert!(!display.keyboard(&other, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (0, false, false));
    assert!(display.keyboard(&owner, input).unwrap());
    assert_eq!(display.frame.keys.report(&owner), (0, false, false));
    for _ in 0..128 {
        assert!(display.keyboard(&owner, input).unwrap());
    }
    assert_eq!(display.frame.keys.report(&owner), (0, false, false));
}

#[test]
fn backpressure_and_short_keymap_writes_do_not_lose_or_duplicate_rights() {
    let mut fs = Store::new();
    let (mut m, stream, _, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    let client = &mut m.display.as_mut().unwrap().clients[0];
    assert_eq!(
        client.socket.enqueue(&vec![0; MAX_QUEUED], vec![], 1),
        Ok(MAX_QUEUED as u64)
    );
    client.get_keyboard(4, 14).unwrap();
    client.get_keyboard(4, 17).unwrap();
    client.flush().unwrap();
    assert_eq!(client.outgoing.len(), 2);
    assert_eq!(stream.recv(&mut [0; 1], false), Ok(1));
    client.flush().unwrap();
    assert_eq!(client.outgoing.len(), 1);
    assert_eq!(stream.recv(&mut vec![0; MAX_QUEUED], true), Ok(MAX_QUEUED));
    assert_eq!(
        stream.recv(&mut vec![0; MAX_QUEUED - 1], false),
        Ok(MAX_QUEUED - 1)
    );
    let mut buf = [0; 128];
    let (n, files) = stream.receive_service(&mut buf).unwrap();
    assert_eq!((n, buf[0], files.len()), (1, 14, 1));
    client.flush().unwrap();
    assert!(client.outgoing.is_empty());
    let (n, files) = stream.receive_service(&mut buf[1..]).unwrap();
    assert_eq!((n, files.len()), (31, 0));
    assert_eq!(Request::read(&buf).unwrap().unwrap().0.id, 14);
    let _ = receive(&mut m, &stream, 17);
    assert_eq!(stream.recv(&mut buf, false), Err(11));
}

#[test]
fn shortcuts_wake_the_second_presented_toplevel_without_new_frames_and_stop_on_unmap() {
    let mut fs = Store::new();
    use crate::context::Registers;

    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let name = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, name).unwrap();
    let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
    m.network(42, [fd, p, name.len() as u64, 0, 0, 0]).unwrap();
    let socket = m.events.socket(fd as i32).unwrap();
    let handle = socket.borrow();
    let stream = handle.pair().unwrap();
    m.enable_display_keyboard().unwrap();
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.client_frame = true;
    begin(&mut m, stream);
    send(stream, &[Word(1)], 8, 4);
    send(stream, &[Word(4), Text("wl_seat"), Word(4), Word(12)], 2, 0);
    send(stream, &[Word(13)], 12, 1);
    read_seat(&mut m, stream);
    let _ = receive(&mut m, stream, 13);

    let (pool_fd, _) = shared(&mut m, p);
    let mut create = Vec::new();
    event(&mut create, 4, 0, &[Word(10), Word(8192)]).unwrap();
    stream.enqueue(&create, vec![m.capture(pool_fd as i32).unwrap()], 1).unwrap();
    send(stream, &[11, 0, 6, 4, 32, 0].map(Word), 10, 0);

    let present = |m: &mut Machine<'_>, surface| {
        send(stream, &[Word(11), Word(0), Word(0)], surface, 1);
        send(stream, &[], surface, 6);
        let _ = output(m, stream);
        let display = m.display.as_mut().unwrap();
        let mut owner = None;
        let _frame = display.frame.take_window(&mut owner).unwrap();
        let owner = owner.unwrap();
        assert_eq!(display.clients[0].surface_id(&owner), Some(surface));
        display.focus_keys(&owner).unwrap();
        owner
    };
    let first = present(&mut m, 7);
    assert_eq!(words(&output(&mut m, stream)), [(1, vec![7, 0]), (4, vec![0; 4])]);

    send(stream, &[Word(17)], 3, 0);
    send(stream, &[Word(18), Word(17)], 5, 2);
    send(stream, &[Word(19)], 18, 1);
    send(stream, &[], 17, 6);
    let configure = output(&mut m, stream);
    let mut rest = configure.as_slice();
    let mut serial = None;
    while let Some((mut msg, n)) = Request::read(rest).unwrap() {
        if (msg.id, msg.opcode) == (18, 0) {
            serial = Some(msg.word().unwrap());
        }
        rest = &rest[n..];
    }
    send(stream, &[Word(serial.unwrap())], 18, 4);
    let second = present(&mut m, 17);
    assert_eq!(*first, *second);
    assert!(!Rc::ptr_eq(&first, &second));
    assert_eq!(words(&output(&mut m, stream)), [
        (2, vec![7]), (1, vec![17, 0]), (4, vec![0; 4]),
    ]);
    drop(handle);
    for (letter, code) in [('l', 38), ('a', 30)] {
        // With no frame callback, a parked client must wake for the key
        // alone. Check the actual Wayland socket and pending poll syscall.
        m.vm.put(p, fd | (1 << 32)).unwrap();
        assert_eq!(m.event_syscall(7, [p, 1, u64::MAX, 0, 0, 0]), Ok(0));
        let mut regs = Registers::default();
        m.rotate(&mut regs, false).unwrap();
        assert!(m.scheduler_parked);
        m.poll_runnable(&mut regs).unwrap();
        assert!(m.scheduler_parked);
        assert!(m.display.as_ref().unwrap().frame.is_none());
        let key = CanvasInput::Key { key: CanvasKey::Letter(letter), ctrl: true, shift: false };
        let event = CanvasInput::decode(key.encode().unwrap()).unwrap();
        let display = m.display.as_mut().unwrap();
        assert!(display.keyboard(&second, event).unwrap());
        m.service_display();
        m.poll_runnable(&mut regs).unwrap();
        assert!(!m.scheduler_parked);
        assert_eq!(regs.rax, 1);
        assert_eq!(m.vm.word(p).unwrap() >> 48, 1);
        assert!(m.display.as_ref().unwrap().frame.is_none());
        let events = words(&output(&mut m, socket.borrow().pair().unwrap()));
        assert_eq!(events.len(), 4);
        assert_eq!(events[0], (4, vec![4, 0, 0, 0]));
        for (idx, state) in [(1, 1), (2, 0)] {
            assert_eq!(events[idx].0, 3);
            assert_eq!(events[idx].1[1..], [code, state]);
        }
        assert_eq!(events[3], (4, vec![0; 4]));
    }
    let handle = socket.borrow();
    let stream = handle.pair().unwrap();
    send(stream, &[Word(0), Word(0), Word(0)], 17, 1);
    send(stream, &[], 17, 6);
    let _ = output(&mut m, stream);
    let display = m.display.as_mut().unwrap();
    assert!(!display.keyboard(&second, CanvasInput::Text('a')).unwrap());
    assert!(output(&mut m, stream).is_empty());
}

#[test]
fn one_recvmsg_after_a_single_epoll_edge_delivers_seat_and_keymap() {
    keymap_after_epoll(false);
}

#[test]
fn an_unread_keymap_stays_watched_when_the_client_keeps_only_a_duplicate() {
    keymap_after_epoll(true);
}

fn keymap_after_epoll(split: bool) {
    use crate::runtime::environment;
    let mut fs = Store::new();
    let mut env = environment(&mut fs);
    let mut m = Machine::new(&mut fs, false);
    m.start_display(&mut env).unwrap();
    m.enable_display_keyboard().unwrap();
    m.display.as_mut().unwrap().interactive = true;
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let address = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, address).unwrap();
    let fd = m.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
    m.network(42, [fd, p, address.len() as u64, 0, 0, 0])
        .unwrap();
    let send = |m: &mut Machine<'_>, bytes: &[u8]| {
        m.vm.write(p, bytes).unwrap();
        let n = bytes.len() as u64;
        assert_eq!(m.files(1, [fd, p, n, 0, 0, 0]), Ok(n));
        m.service_display();
    };
    let mut batch = Vec::new();
    event(&mut batch, 1, 1, &[Word(2)]).unwrap();
    send(&mut m, &batch);
    assert!(m.files(0, [fd, p, 4096, 0, 0, 0]).unwrap() > 0);
    let ep = m.event_syscall(291, [0; 6]).unwrap();
    m.vm.put(p, (1 << 31) | 1).unwrap();
    m.vm.put(p + 4, 19).unwrap();
    assert_eq!(m.event_syscall(233, [ep, 1, fd, p, 0, 0]), Ok(0));
    batch.clear();
    event(
        &mut batch,
        2,
        0,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
    )
    .unwrap();
    let wait = [ep, p + 224, 1, 0, 0, 0];
    if split {
        send(&mut m, &batch);
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(m.files(0, [fd, p, 32, 0, 0, 0]), Ok(32));
        batch.clear();
    }
    event(&mut batch, 12, 1, &[Word(13)]).unwrap();
    send(&mut m, &batch);
    let fd = if split {
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert!(m.close_fd(fd as i32));
        alias
    } else {
        fd
    };
    assert_eq!(m.event_syscall(232, wait), Ok(1));
    assert_eq!(m.vm.word(p + 228), Ok(19));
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
    let expected = if split { 32 } else { 64 };
    assert_eq!(m.message(fd as i32, p, 0, false), Ok(expected));
    assert_eq!(m.vm.word(p + 40), Ok(24));
    assert_eq!(m.vm.word(p + 48).unwrap() as u32, 0);
    let map = m.vm.word(p + 80).unwrap() & 0xffff_ffff;
    let bytes = m.vm.read(p + 256, expected as usize).unwrap();
    let mut rest = &bytes[..];
    let events = [(12, 0), (12, 1), (13, 0), (13, 5)];
    for &(id, op) in &events[if split { 2 } else { 0 }..] {
        let (mut row, length) = Request::read(rest).unwrap().unwrap();
        assert_eq!((row.id, row.opcode), (id, op));
        if (id, op) == (13, 0) {
            assert_eq!(
                (row.word(), row.word()),
                (Ok(1), Ok(keymap::build().len() as u32))
            );
        }
        rest = &rest[length..];
    }
    assert!(rest.is_empty());
    assert_eq!(m.files(0, [map, p + 512, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"xkb_keymap");
    assert_eq!(m.event_syscall(232, wait), Ok(0));
    assert_eq!(m.files(0, [fd, p + 512, 1, 0, 0, 0]), Err(11));
}
