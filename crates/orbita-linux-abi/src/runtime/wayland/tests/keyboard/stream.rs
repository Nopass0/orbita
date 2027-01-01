//! Exercise actual keyboard bindings and read complete little-endian events.
use super::*;

#[test]
fn a_full_reply_queue_cannot_split_a_stroke_or_skip_modifier_reset() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    m.display.as_mut().unwrap().focus_keys(&owner).unwrap();
    assert!(!output(&mut m, &stream).is_empty());
    let d = m.display.as_mut().unwrap();
    for (ch, required) in [('a', 48), ('A', 104)] {
        for available in [0, 24, required - 28, required - 1] {
            let bytes = MAX_STREAM - available;
            let client = &mut d.clients[0];
            client.output.clear();
            client.output.resize(bytes, 0x65);
            let serial = client.serial;
            assert_eq!(
                d.keyboard(&owner, CanvasInput::Text(ch)),
                Err("Wayland reply limit")
            );
            let client = &d.clients[0];
            assert_eq!(client.serial, serial);
            assert_eq!(client.output.len(), bytes);
            assert!(client.output.iter().all(|&b| b == 0x65));
        }
    }
}

#[test]
fn every_receiver_gets_the_whole_stroke_or_none_and_serial_zero_is_skipped() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    let client = &mut m.display.as_mut().unwrap().clients[0];
    client.get_keyboard(4, 14).unwrap();
    client.flush().unwrap();
    let _ = receive(&mut m, &stream, 14);
    m.display.as_mut().unwrap().focus_keys(&owner).unwrap();
    assert!(!output(&mut m, &stream).is_empty());
    let d = m.display.as_mut().unwrap();
    let client = &mut d.clients[0];
    client.serial = u32::MAX - 1;
    client.output.resize(MAX_STREAM - 48, 0x74);
    assert_eq!(
        d.keyboard(&owner, CanvasInput::Text('x')),
        Err("Wayland reply limit")
    );
    let client = &mut d.clients[0];
    assert_eq!(client.serial, u32::MAX - 1);
    assert_eq!(client.output.len(), MAX_STREAM - 48);
    assert!(client.output.iter().all(|&b| b == 0x74));
    client.output.truncate(MAX_STREAM - 96);
    assert!(d.keyboard(&owner, CanvasInput::Text('x')).unwrap());
    let client = &d.clients[0];
    assert_eq!(client.output.len(), MAX_STREAM);
    assert_eq!(client.serial, 3);
    let mut tail = &client.output[MAX_STREAM - 96..];
    for (serial, id, state) in [(u32::MAX, 13, 1), (1, 13, 0), (2, 14, 1), (3, 14, 0)] {
        let (mut event, size) = Request::read(tail).unwrap().unwrap();
        assert_eq!((event.id, event.opcode, event.word()), (id, 3, Ok(serial)));
        let _ms = event.word().unwrap();
        assert_eq!((event.word(), event.word()), (Ok(45), Ok(state)));
        event.done().unwrap();
        tail = &tail[size..];
    }
    assert!(tail.is_empty());
}

#[test]
fn sustained_mixed_text_arrives_in_order_at_the_local_socket_with_every_key_up() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = setup(&mut fs);
    let _ = receive(&mut m, &stream, 13);
    m.display.as_mut().unwrap().focus_keys(&owner).unwrap();
    assert!(!output(&mut m, &stream).is_empty());
    let display = m.display.as_mut().unwrap();
    let sequence = [('a', 30, 0), ('A', 30, 1), ('7', 8, 0), (':', 39, 1)];
    for _ in 0..31 {
        for (letter, _, _) in sequence {
            assert!(display.keyboard(&owner, CanvasInput::Text(letter)).unwrap());
        }
    }
    let client = &mut display.clients[0];
    let mut bytes = vec![0; client.output.len()];
    client.flush().unwrap();
    assert_eq!(stream.recv(&mut bytes, false), Ok(bytes.len()));
    let mut events = words(&bytes).into_iter();
    for _ in 0..31 {
        for (_, code, mask) in sequence {
            if mask != 0 {
                assert_eq!(events.next(), Some((4, vec![mask, 0, 0, 0])));
            }
            let (op, down) = events.next().unwrap();
            assert_eq!(op, 3);
            assert_eq!(down[1..], [code, 1]);
            assert_eq!(events.next(), Some((3, vec![down[0], code, 0])));
            if mask != 0 {
                assert_eq!(events.next(), Some((4, vec![0, 0, 0, 0])));
            }
        }
    }
    assert!(events.next().is_none());
}
