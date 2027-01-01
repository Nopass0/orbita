use super::*;
use geometry::Size;
use orbita_abi::window::WindowAction;
use pointer::Input;

fn native<'a>(fs: &'a mut Store) -> (Machine<'a>, Local, Rc<(u32, u32)>) {
    let (mut m, stream, _) = connected(fs);
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.client_frame = true;
    configure(&mut m, &stream, true);
    send(&stream, &[Word(1)], 8, 4);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
        2,
        0,
    );
    send(&stream, &[Word(13)], 12, 0);
    send(&stream, &[Word(9), Word(9), Word(720), Word(500)], 8, 3);
    send(&stream, &[Word(340), Word(400)], 9, 8);
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    let owner = Rc::new((720, 500));
    let display = m.display.as_mut().unwrap();
    let Some(Object::Surface(s)) = display.clients[0].objects.get_mut(&7) else {
        panic!()
    };
    assert_eq!(s.placement.viewport(738, 518), Some([9, 9, 720, 500]));
    s.owner = Some(owner.clone());
    (m, stream, owner)
}

fn press(m: &mut Machine<'_>, stream: &Local, owner: &Rc<(u32, u32)>) -> u32 {
    assert!(
        m.display
            .as_mut()
            .unwrap()
            .pointer(owner, 40, 8, Input::Press)
            .unwrap()
    );
    let reply = output(m, stream);
    let mut at = 0;
    while let Some((mut message, n)) = Request::read(&reply[at..]).unwrap() {
        if (message.id, message.opcode) == (13, 3) {
            let serial = message.word().unwrap();
            let _ms = message.word().unwrap();
            assert_eq!((message.word(), message.word()), (Ok(0x110), Ok(1)));
            message.done().unwrap();
            assert_eq!(at + n, reply.len());
            return serial;
        }
        at += n;
    }
    panic!("missing pointer press")
}

fn command(m: &mut Machine<'_>, owner: &Rc<(u32, u32)>) -> Option<WindowAction> {
    m.display
        .as_mut()
        .unwrap()
        .update(owner, None)
        .unwrap()
        .unwrap()
        .command
}

#[cfg(not(feature = "tools"))]
#[test]
fn departure_waits_for_release_and_only_leaves_the_actual_presented_surface_once() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    press(&mut m, &stream, &owner);
    m.display.as_mut().unwrap().pointer_leave(&owner).unwrap();
    assert!(output(&mut m, &stream).is_empty());
    assert!(m.display.as_mut().unwrap().pointer(&owner, 40, 8, Input::Release).unwrap());
    assert!(!output(&mut m, &stream).is_empty());
    m.display.as_mut().unwrap().pointer_leave(&Rc::new(*owner)).unwrap();
    assert!(output(&mut m, &stream).is_empty());
    m.display.as_mut().unwrap().pointer_leave(&owner).unwrap();
    m.display.as_mut().unwrap().pointer_leave(&owner).unwrap();
    let reply = output(&mut m, &stream);
    let (mut r, n) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((r.id, r.opcode, n), (13, 1, reply.len()));
    assert!(r.word().unwrap() > 0);
    assert_eq!(r.word(), Ok(7));
    r.done().unwrap();
    assert!(m.display.as_mut().unwrap().pointer(&owner, 40, 8, Input::Move).unwrap());
    let reply = output(&mut m, &stream);
    let (r, _) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((r.id, r.opcode), (13, 0));
}

#[test]
fn movement_is_bound_to_one_live_press_on_its_own_surface_and_seat() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    let serial = press(&mut m, &stream, &owner);
    // A serial from a previous operation must neither move nor consume.
    send(&stream, &[Word(12), Word(serial - 1)], 9, 5);
    output(&mut m, &stream);
    assert_eq!(command(&mut m, &owner), None);
    send(&stream, &[Word(12), Word(serial)], 9, 5);
    output(&mut m, &stream);
    let unrelated = Rc::new(*owner);
    assert!(
        m.display
            .as_mut()
            .unwrap()
            .update(&unrelated, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(command(&mut m, &owner), Some(WindowAction::Move));
    send(&stream, &[Word(12), Word(serial), Word(10)], 9, 6);
    output(&mut m, &stream);
    assert_eq!(command(&mut m, &owner), None);
    let serial = press(&mut m, &stream, &owner);
    assert!(
        m.display
            .as_mut()
            .unwrap()
            .pointer(&owner, 40, 8, Input::Release)
            .unwrap()
    );
    send(&stream, &[Word(12), Word(serial)], 9, 5);
    output(&mut m, &stream);
    assert_eq!(command(&mut m, &owner), None);
    let serial = press(&mut m, &stream, &owner);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(18)],
        2,
        0,
    );
    send(&stream, &[Word(18), Word(serial)], 9, 5);
    output(&mut m, &stream);
    assert_eq!(command(&mut m, &owner), None);
}

#[test]
fn all_resize_edges_round_trip_only_for_a_valid_pointer_grab() {
    for edge in [1, 2, 4, 5, 6, 8, 9, 10] {
        let mut fs = Store::new();
        let (mut m, stream, owner) = native(&mut fs);
        let serial = press(&mut m, &stream, &owner);
        send(&stream, &[Word(12), Word(serial), Word(edge)], 9, 6);
        output(&mut m, &stream);
        assert_eq!(
            command(&mut m, &owner),
            Some(WindowAction::Resize(edge as u8))
        );
    }
    for edge in [3, 7, 11, 15, 257, u32::MAX] {
        let mut fs = Store::new();
        let (mut m, stream, owner) = native(&mut fs);
        let serial = press(&mut m, &stream, &owner);
        send(&stream, &[Word(12), Word(serial), Word(edge)], 9, 6);
        output(&mut m, &stream);
        assert!(m.display.as_ref().unwrap().clients.is_empty());
    }
}

fn resize_reply(m: &mut Machine<'_>, stream: &Local, expected: &[u32]) -> u32 {
    let response = output(m, stream);
    let (mut top, n) = Request::read(&response).unwrap().unwrap();
    assert_eq!((top.id, top.opcode), (9, 0));
    for &arg in expected {
        assert_eq!(top.word(), Ok(arg));
    }
    top.done().unwrap();
    let (mut shell, size) = Request::read(&response[n..]).unwrap().unwrap();
    assert_eq!((shell.id, shell.opcode), (8, 0));
    let serial = shell.word().unwrap();
    shell.done().unwrap();
    assert_eq!(size + n, response.len());
    serial
}

#[test]
fn resize_coalesces_until_ack_and_bounds_the_full_hd_backing() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    let desktop = m.display.as_mut().unwrap();
    let full = Size {
        width: 3840,
        height: 2160,
        maximized: true,
    };
    let update = desktop.update(&owner, Some(full)).unwrap().unwrap();
    assert_eq!(update.constraints.limits, [340, 400, 0, 0]);
    assert_eq!(update.constraints.caption, [24, 48, 128]);
    let serial = resize_reply(&mut m, &stream, &[1902, 1062, 8, 1, 4]);
    assert!(serial > 1);
    let desktop = m.display.as_mut().unwrap();
    for width in [820, 720, 110] {
        desktop
            .update(
                &owner,
                Some(Size {
                    width,
                    height: 500,
                    maximized: false,
                }),
            )
            .unwrap();
    }
    assert!(output(&mut m, &stream).is_empty());
    send(&stream, &[Word(serial)], 8, 4);
    output(&mut m, &stream);
    command(&mut m, &owner);
    let next = resize_reply(&mut m, &stream, &[340, 500, 4, 4]);
    assert!(next > serial);
    send(&stream, &[Word(next)], 8, 4);
    output(&mut m, &stream);
    command(&mut m, &owner);
    assert!(output(&mut m, &stream).is_empty());
}

#[test]
fn title_buttons_and_close_target_only_the_foreground_extent() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    for (op, action) in [
        (9, WindowAction::Maximize),
        (10, WindowAction::Restore),
        (13, WindowAction::Minimize),
    ] {
        send(&stream, &[], 9, op);
        output(&mut m, &stream);
        assert_eq!(command(&mut m, &owner), Some(action));
        assert_eq!(command(&mut m, &owner), None);
    }
    let desktop = m.display.as_mut().unwrap();
    assert!(!desktop.close(&Rc::new(*owner)).unwrap());
    assert!(desktop.close(&owner).unwrap());
    let response = output(&mut m, &stream);
    let (message, n) = Request::read(&response).unwrap().unwrap();
    assert_eq!(
        (message.id, message.opcode, n, response.len()),
        (9, 1, 8, 8)
    );
    send(&stream, &[Word(0), Word(0), Word(0)], 7, 1);
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    let desktop = m.display.as_mut().unwrap();
    assert!(!desktop.close(&owner).unwrap());
    assert!(desktop.update(&owner, None).unwrap().is_none());
}

#[test]
fn size_limits_are_atomic_and_invalid_pairs_reject_the_surface() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    send(&stream, &[Word(320), Word(240)], 9, 7);
    output(&mut m, &stream);
    let state = m
        .display
        .as_mut()
        .unwrap()
        .update(&owner, None)
        .unwrap()
        .unwrap();
    assert_eq!(state.constraints.limits, [340, 400, 0, 0]);
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    assert!(m.display.as_ref().unwrap().clients.is_empty());
}

#[test]
fn exterior_shadow_keeps_coordinates_and_resize_does_not_send_duplicate_enter() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    let desktop = m.display.as_mut().unwrap();
    assert!(!desktop.pointer(&owner, 720, 0, Input::Move).unwrap());
    assert!(desktop.pointer(&owner, 0, 0, Input::Move).unwrap());
    let reply = output(&mut m, &stream);
    let (mut enter, n) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((enter.id, enter.opcode), (13, 0));
    let _serial = enter.word().unwrap();
    assert_eq!(enter.word(), Ok(7));
    assert_eq!((enter.word(), enter.word()), (Ok(9 << 8), Ok(9 << 8)));
    enter.done().unwrap();
    let (motion, len) = Request::read(&reply[n..]).unwrap().unwrap();
    assert_eq!((motion.id, motion.opcode, n + len), (13, 2, reply.len()));

    press(&mut m, &stream, &owner);
    let resized = Rc::new((760, 490));
    let desktop = m.display.as_mut().unwrap();
    let client = &mut desktop.clients[0];
    let Some(Object::Surface(s)) = client.objects.get_mut(&7) else {
        panic!()
    };
    s.owner = Some(resized.clone());
    client.resize_focus(&owner, &resized);
    assert!(client.grab.is_none());
    assert!(!desktop.pointer(&owner, 700, 490, Input::Move).unwrap());
    assert!(desktop.pointer(&resized, 759, 489, Input::Move).unwrap());
    let reply = output(&mut m, &stream);
    let (mut motion, n) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((motion.id, motion.opcode, n), (13, 2, reply.len()));
    let _ms = motion.word().unwrap();
    assert_eq!((motion.word(), motion.word()), (Ok(768 << 8), Ok(498 << 8)));
    send(&stream, &[Word(0), Word(0), Word(0)], 7, 1);
    send(&stream, &[], 7, 6);
    let reply = output(&mut m, &stream);
    let (mut leave, n) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((leave.id, leave.opcode), (13, 1));
    let _serial = leave.word().unwrap();
    assert_eq!(leave.word(), Ok(7));
    leave.done().unwrap();
    let (mut screen, len) = Request::read(&reply[n..]).unwrap().unwrap();
    assert_eq!((screen.id, screen.opcode, screen.word()), (7, 1, Ok(6)));
    screen.done().unwrap();
    assert_eq!(n + len, reply.len());
}

#[test]
fn missing_negative_and_stale_geometry_show_the_whole_buffer() {
    let mut placement = geometry::Placement::default();
    assert!(placement.viewport(740, 520).is_none());
    placement.content([8, 9], 722, 502);
    placement.apply().unwrap();
    assert_eq!(placement.viewport(740, 520), Some([8, 9, 722, 502]));
    for (origin, w, h) in [
        ([u32::MAX, 0], 722, 502),
        ([8, 9], 740, 521),
        ([0, 0], 10, 10),
        ([19, 9], 722, 502),
    ] {
        placement.content(origin, w, h);
        placement.apply().unwrap();
        assert!(placement.viewport(740, 520).is_none());
        assert_eq!(placement.origin, [0, 0]);
    }
}

#[test]
fn only_a_persistent_unmap_of_the_last_presented_window_ends_the_view() {
    use geometry::Visibility;
    use crate::time::{Duration, Instant};

    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    let now = Instant::now();
    let later = |ms| now + Duration::from_millis(ms);
    let display = m.display.as_ref().unwrap();
    let mut visible = Visibility::Mapped;
    assert!(!visible.last_window_closed(display, now));
    send(&stream, &[Word(0), Word(0), Word(0)], 7, 1);
    output(&mut m, &stream);
    // Null attachment without a commit must leave the current buffer live.
    assert!(!visible.last_window_closed(m.display.as_ref().unwrap(), later(3000)));
    assert!(matches!(visible, Visibility::Mapped));
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    let mut initial = Visibility::default();
    assert!(!initial.last_window_closed(display, later(3000)));
    assert!(!initial.last_window_closed(display, later(6000)));
    assert!(!visible.last_window_closed(display, later(3000)));
    assert!(!visible.last_window_closed(display, later(4999)));
    assert!(!display.pointer(&owner, 1, 1, Input::Press).unwrap());

    // A configure handshake for a replacement window cancels the timeout.
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    assert!(!visible.last_window_closed(display, later(5000)));
    assert!(matches!(visible, Visibility::Mapped));
    let Some(Object::Surface(surface)) = display.clients[0].objects.get_mut(&7) else {
        panic!()
    };
    surface.configure = None;
    surface.owner = Some(Rc::new(*owner));
    assert!(!visible.last_window_closed(display, later(8000)));
    send(&stream, &[], 9, 0);
    output(&mut m, &stream);
    let display = m.display.as_ref().unwrap();
    assert!(!visible.last_window_closed(display, later(10_000)));
    assert!(!visible.last_window_closed(display, later(11_999)));
    assert!(visible.last_window_closed(display, later(12_000)));
}

#[test]
fn first_configure_uses_only_committed_hints_and_clamps_to_the_display() {
    let mut p = geometry::Placement::default();
    p.limit([820, 400], true);
    p.limit([0, 488], false);
    assert_eq!(p.initial(true), [720, 504]);
    p.apply().unwrap();
    assert_eq!(p.initial(true), [820, 488]);
    assert_eq!(p.initial(false), [960, 488]);
    p.limit([2048, 1440], true);
    p.limit([0, 0], false);
    p.apply().unwrap();
    assert_eq!(p.initial(true), [1920, 1080]);
}

#[test]
fn client_acknowledgement_is_not_followed_by_an_identical_resize() {
    let mut fs = Store::new();
    let (mut m, stream, owner) = native(&mut fs);
    let initial = Size { width: 720, height: 504, maximized: false };
    let display = m.display.as_mut().unwrap();
    display.update(&owner, Some(initial)).unwrap().unwrap();
    assert!(output(&mut m, &stream).is_empty());
    let display = m.display.as_mut().unwrap();
    display.update(&owner, Some(Size { maximized: true, ..initial })).unwrap().unwrap();
    assert!(resize_reply(&mut m, &stream, &[720, 504, 8, 1, 4]) > 1);
}
