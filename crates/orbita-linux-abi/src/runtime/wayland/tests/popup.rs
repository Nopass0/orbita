//! Cross the actual private display socket for configure, ack, attachment,
//! dismissal and recycled damage. No out-of-band image or menu is injected.
use super::super::pointer::Input;
use super::*;

fn events(bytes: &[u8], id: u32, opcode: u16) -> Vec<Vec<u32>> {
    let mut rest = bytes;
    let mut out = Vec::new();
    while let Some((mut r, n)) = Request::read(rest).unwrap() {
        if (r.id, r.opcode) == (id, opcode) {
            let mut words = Vec::new();
            while r.done().is_err() {
                words.push(r.word().unwrap());
            }
            out.push(words);
        }
        rest = &rest[n..];
    }
    assert!(rest.is_empty());
    out
}

fn map_root(m: &mut Machine<'_>, stream: &Local, a: u64) -> Rc<(u32, u32)> {
    m.vm.write(a, &[20, 40, 60, 255].repeat(30)).unwrap();
    send(stream, &[Word(4), Text("wl_seat"), Word(4), Word(14)], 2, 0);
    send(stream, &[Word(15)], 14, 0);
    send(stream, &[11, 0, 0].map(Word), 7, 1);
    send(stream, &[], 7, 6);
    assert_eq!(events(&output(m, stream), 11, 0).len(), 1);
    let d = m.display.as_mut().unwrap();
    let mut owner = None;
    let frame = d.take_window(&mut owner).unwrap().unwrap();
    assert_eq!(frame.dimensions(), (6, 4));
    d.frame.recycle_window(frame);
    owner.unwrap()
}

fn configure(m: &mut Machine<'_>, stream: &Local, parent: u32, positioner: u32, grab: Option<u32>) {
    let id = positioner;
    send(stream, &[Word(id)], 5, 1);
    send(stream, &[Word(2), Word(2)], id, 1);
    send(stream, &[1, 1, 1, 0].map(Word), id, 2);
    send(stream, &[Word(8)], id, 3);
    send(stream, &[Word(8)], id, 4);
    send(stream, &[Word(id + 1)], 3, 0);
    send(stream, &[Word(id + 2), Word(id + 1)], 5, 2);
    send(stream, &[id + 3, parent, id].map(Word), id + 2, 2);
    // The positioner is mutable and reusable. Once it is destroyed this
    // popup must retain its original location and size.
    send(stream, &[7, 9].map(Word), id, 1);
    send(stream, &[], id, 0);
    if let Some(serial) = grab {
        send(stream, &[Word(14), Word(serial)], id + 3, 1);
    }
    send(stream, &[], id + 1, 6);
    let reply = output(m, stream);
    assert_eq!(events(&reply, id + 3, 0), [vec![2, 1, 2, 2]]);
    let serial = events(&reply, id + 2, 0)[0][0];
    send(stream, &[Word(serial)], id + 2, 4);
    send(stream, &[id + 4, 256, 2, 2, 12, 0].map(Word), 12, 0);
}

fn attach(m: &mut Machine<'_>, stream: &Local, id: u32) {
    send(stream, &[id + 4, 0, 0].map(Word), id + 1, 1);
    send(stream, &[], id + 1, 6);
    let reply = output(m, stream);
    assert_eq!(events(&reply, id + 4, 0).len(), 1);
}

#[test]
fn popup_only_redraw_is_frozen_blended_and_never_becomes_parent_damage() {
    let mut fs = Store::new();
    let (mut m, stream, [a, b]) = damage::setup(&mut fs);
    let root = map_root(&mut m, &stream, a);
    configure(&mut m, &stream, 8, 20, None);
    let rgba = [
        10, 20, 30, 128, 30, 40, 50, 255, 99, 99, 99, 99, 0, 0, 0, 0, 3, 2, 1, 255,
    ];
    m.vm.write(b + 256, &rgba).unwrap();
    attach(&mut m, &stream, 20);
    // Overwrite the shared memory immediately after wl_buffer.release.
    m.vm.write(b + 256, &[240; 20]).unwrap();
    let mut shown = None;
    let d = m.display.as_mut().unwrap();
    let frame = d.take_window(&mut shown).unwrap().unwrap();
    assert!(Rc::ptr_eq(shown.as_ref().unwrap(), &root));
    assert_eq!(&frame.rows()[40..48], &[20, 40, 60, 255, 30, 40, 50, 255]);
    assert_eq!(&frame.rows()[72..80], &[20, 40, 60, 255, 3, 2, 1, 255]);
    assert_eq!(frame.stride(), 32);
    assert!(d.click(&root, 3, 1).unwrap());
    let reply = output(&mut m, &stream);
    assert_eq!(&events(&reply, 15, 0)[0][1..], &[21, 256, 0]);
    // Popup destroyed while its last composed frame is still checked out.
    send(&stream, &[], 23, 0);
    send(&stream, &[], 22, 0);
    send(&stream, &[], 21, 0);
    let reply = output(&mut m, &stream);
    assert!(events(&reply, 23, 1).is_empty());
    assert_eq!(&events(&reply, 15, 1)[0][1..], &[21]);
    let d = m.display.as_mut().unwrap();
    assert!(d.take_window(&mut shown).unwrap().is_none());
    d.frame.recycle_window(frame);
    let restored = d.take_window(&mut shown).unwrap().unwrap();
    assert_eq!(restored.rows(), &[20, 40, 60, 255].repeat(30));
    d.frame.recycle_window(restored);
    assert!(d.take_window(&mut shown).unwrap().is_none());

    // A subsequent partial read must also start from that clean background.
    m.vm.write(a, &[7, 8, 9, 255]).unwrap();
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    send(&stream, &[0, 0, 1, 1].map(Word), 7, 9);
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    let d = m.display.as_mut().unwrap();
    let partial = d.take_window(&mut shown).unwrap().unwrap();
    assert_eq!(&partial.rows()[..4], &[7, 8, 9, 255]);
    assert_eq!(&partial.rows()[4..], &[20, 40, 60, 255].repeat(29));
    assert_eq!(d.frame.copy_totals(), (124, 1));
}

#[test]
fn popup_grab_dismisses_outside_without_passing_press_or_release_to_parent() {
    let mut fs = Store::new();
    let (mut m, stream, [a, b]) = damage::setup(&mut fs);
    let root = map_root(&mut m, &stream, a);
    let d = m.display.as_mut().unwrap();
    assert!(d.pointer(&root, 1, 1, Input::Press).unwrap());
    let serial = events(&output(&mut m, &stream), 15, 3)[0][0];
    configure(&mut m, &stream, 8, 20, Some(serial));
    m.vm.write(b + 256, &[255; 20]).unwrap();
    attach(&mut m, &stream, 20);
    let d = m.display.as_mut().unwrap();
    assert!(Rc::ptr_eq(&d.clients[0].key_owner(&root), &root));
    let mut shown = None;
    let frame = d.take_window(&mut shown).unwrap().unwrap();
    d.frame.recycle_window(frame);
    assert!(!Rc::ptr_eq(&d.clients[0].key_owner(&root), &root));
    assert!(d.pointer(&root, 0, 0, Input::Press).unwrap());
    assert!(d.pointer(&root, 0, 0, Input::Release).unwrap());
    assert!(Rc::ptr_eq(&d.clients[0].key_owner(&root), &root));
    let reply = output(&mut m, &stream);
    assert_eq!(events(&reply, 23, 1).len(), 1);
    assert!(events(&reply, 15, 3).is_empty());
    let d = m.display.as_mut().unwrap();
    assert!(d.click(&root, 0, 0).unwrap());
    assert_eq!(events(&output(&mut m, &stream), 15, 3).len(), 2);
}
