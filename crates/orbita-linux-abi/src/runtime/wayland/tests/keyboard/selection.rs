use super::*;

const MANAGER: u32 = 20;
const DEVICE: u32 = 21;
const SOURCE: u32 = 22;
const MIME: &str = "text/plain;charset=utf-8";

fn device(m: &mut Machine<'_>, stream: &Local) {
    send(
        stream,
        &[
            Word(8),
            Text("wl_data_device_manager"),
            Word(2),
            Word(MANAGER),
        ],
        2,
        0,
    );
    send(stream, &[Word(DEVICE), Word(12)], MANAGER, 1);
    assert!(output(m, stream).is_empty());
}

fn key(m: &mut Machine<'_>, stream: &Local, owner: &Rc<(u32, u32)>) -> u32 {
    let display = m.display.as_mut().unwrap();
    assert!(display.keyboard(owner, CanvasInput::Text('c')).unwrap());
    let bytes = output(m, stream);
    let mut events = bytes.as_slice();
    while let Some((mut event, n)) = Request::read(events).unwrap() {
        if event.id == 13 && event.opcode == 3 {
            return event.word().unwrap();
        }
        events = &events[n..];
    }
    panic!("no keyboard serial")
}

fn offer(bytes: &[u8]) -> u32 {
    let (mut header, _) = Request::read(bytes).unwrap().unwrap();
    assert_eq!((header.id, header.opcode), (DEVICE, 0));
    let id = header.word().unwrap();
    assert!(id >= 0xff00_0000);
    let mut expected = Vec::new();
    event(&mut expected, DEVICE, 0, &[Word(id)]).unwrap();
    event(&mut expected, id, 0, &[Text(MIME)]).unwrap();
    event(&mut expected, DEVICE, 5, &[Word(id)]).unwrap();
    assert_eq!(bytes, expected);
    id
}

fn select(m: &mut Machine<'_>, stream: &Local, owner: &Rc<(u32, u32)>) -> u32 {
    let fd = receive(m, stream, 13);
    assert!(m.close_fd(fd as i32));
    device(m, stream);
    let serial = key(m, stream, owner);
    send(stream, &[Word(SOURCE)], MANAGER, 0);
    send(stream, &[Text(MIME)], SOURCE, 0);
    send(stream, &[Text(MIME)], SOURCE, 0);
    send(stream, &[Word(SOURCE), Word(serial)], DEVICE, 1);
    offer(&output(m, stream))
}

fn transfer(m: &mut Machine<'_>, stream: &Local, id: u32, mime: &str, p: u64) -> u64 {
    m.event_syscall(293, [p, 2048, 0, 0, 0, 0]).unwrap();
    let pair = m.vm.word(p).unwrap();
    let writer = (pair >> 32) as i32;
    let mut message = Vec::new();
    event(&mut message, id, 1, &[Text(mime)]).unwrap();
    stream
        .enqueue(&message, vec![m.capture(writer).unwrap()], 1)
        .unwrap();
    assert!(m.close_fd(writer));
    m.service_display();
    pair as u32 as u64
}

#[test]
fn only_a_focused_target_receives_an_offer_and_one_real_pipe_writer_moves_to_the_owner() {
    let mut fs = Store::new();
    let (mut m, sender, original, p) = setup(&mut fs);
    let old = select(&mut m, &sender, &original);
    let receiver = connect(&mut m, p).unwrap();
    begin(&mut m, &receiver);
    send(
        &receiver,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
        2,
        0,
    );
    read_seat(&mut m, &receiver);
    device(&mut m, &receiver);
    let target = Rc::new(*original);
    let display = m.display.as_mut().unwrap();
    let Some(Object::Surface(surface)) = display.clients[1].objects.get_mut(&7) else {
        panic!()
    };
    surface.owner = Some(target.clone());
    display.focus_keys(&target).unwrap();
    let id = offer(&output(&mut m, &receiver));
    let _leave = output(&mut m, &sender);
    for (socket, object, mime) in [(&sender, old, MIME), (&receiver, id, "text/html")] {
        let read = transfer(&mut m, socket, object, mime, p);
        assert_eq!(m.files(0, [read, p, 8, 0, 0, 0]), Ok(0));
        assert_eq!(sender.unread(), 0);
    }
    let read = transfer(&mut m, &receiver, id, MIME, p);
    let mut buf = [0; 128];
    let (size, mut rights) = sender.receive_service(&mut buf).unwrap();
    let mut expected = Vec::new();
    event(&mut expected, SOURCE, 1, &[Text(MIME)]).unwrap();
    assert_eq!(&buf[..size], expected);
    assert_eq!(rights.len(), 1);
    let write = m.install(rights.pop().unwrap(), true).unwrap();
    m.vm.write(p, b"message").unwrap();
    assert_eq!(m.files(1, [write as u64, p, 7, 0, 0, 0]), Ok(7));
    assert!(m.close_fd(write));
    assert_eq!(m.files(0, [read, p + 128, 8, 0, 0, 0]), Ok(7));
    assert_eq!(m.vm.read(p + 128, 7).unwrap(), b"message");
    assert_eq!(m.files(0, [read, p, 8, 0, 0, 0]), Ok(0));
    drop(sender);
    let mut cleared = Vec::new();
    event(&mut cleared, DEVICE, 5, &[Word(0)]).unwrap();
    assert_eq!(output(&mut m, &receiver), cleared);
    let read = transfer(&mut m, &receiver, id, MIME, p);
    assert_eq!(m.files(0, [read, p, 8, 0, 0, 0]), Ok(0));
}

#[test]
fn invalid_serial_and_unsupported_file_never_publish_bytes_or_leak_a_descriptor() {
    let mut fs = Store::new();
    let (mut m, stream, owner, p) = setup(&mut fs);
    let id = select(&mut m, &stream, &owner);
    let invalid = SOURCE + 1;
    send(&stream, &[Word(invalid)], MANAGER, 0);
    send(&stream, &[Text("text/html")], invalid, 0);
    send(&stream, &[Word(invalid), Word(0)], DEVICE, 1);
    let mut cancelled = Vec::new();
    event(&mut cancelled, invalid, 2, &[]).unwrap();
    assert_eq!(output(&mut m, &stream), cancelled);
    let (file, _) = shared(&mut m, p);
    let mut receive = Vec::new();
    event(&mut receive, id, 1, &[Text(MIME)]).unwrap();
    stream
        .enqueue(&receive, vec![m.capture(file as i32).unwrap()], 1)
        .unwrap();
    assert!(output(&mut m, &stream).is_empty());
    assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    send(&stream, &[Word(0), Word(0)], id, 0);
    send(&stream, &[], id, 2);
    assert!(output(&mut m, &stream).is_empty());
    let serial = key(&mut m, &stream, &owner);
    send(&stream, &[Word(0), Word(serial)], DEVICE, 1);
    let mut cleared = Vec::new();
    event(&mut cleared, DEVICE, 5, &[Word(0)]).unwrap();
    event(&mut cleared, SOURCE, 2, &[]).unwrap();
    assert_eq!(output(&mut m, &stream), cleared);
    send(&stream, &[], DEVICE, 2);
    let mut released = Vec::new();
    event(&mut released, 1, 1, &[Word(DEVICE)]).unwrap();
    assert_eq!(output(&mut m, &stream), released);
}

#[test]
fn data_device_is_not_advertised_without_an_interactive_keyboard() {
    for (interactive, keyboard, expected) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let mut fs = Store::new();
        let (mut m, stream, _) = connected(&mut fs);
        if keyboard {
            m.enable_display_keyboard().unwrap();
        }
        m.display.as_mut().unwrap().interactive = interactive;
        send(&stream, &[Word(2)], 1, 1);
        let bytes = output(&mut m, &stream);
        let name = b"wl_data_device_manager";
        assert_eq!(bytes.windows(name.len()).any(|s| s == name), expected);
        device(&mut m, &stream);
        assert!(m.display.as_ref().unwrap().clients.is_empty());
    }
}
