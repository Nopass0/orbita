use super::*;
use crate::runtime::unix::MAX_QUEUED;
use orbita_abi::window::{CanvasInput, CanvasKey};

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
    let response = output(&mut m, &stream);
    // No ancillary data on the seat announcement, even if get_keyboard
    // followed the bind in the same request packet.
    let (mut r, _) = Request::read(&response).unwrap().unwrap();
    assert_eq!((r.id, r.opcode, r.word()), (12, 0, Ok(3)));
    let owner = Rc::new((640, 480));
    let client = &mut m.display.as_mut().unwrap().clients[0];
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else {
        panic!()
    };
    s.owner = Some(owner.clone());
    (m, stream, owner, p)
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
    for fd in [a, b] {
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!(m.vm.read(address, expected.len()).unwrap(), expected);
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
    assert_eq!(
        stream.recv(&mut vec![0; MAX_QUEUED], false),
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
