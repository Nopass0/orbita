use super::*;

fn view(d: &mut Desktop) -> &mut NativeView {
    let App::Native(v) = &mut d.windows[0].app else {
        panic!()
    };
    v
}

fn route(d: &mut Desktop, t: u32, inside: bool, down: bool, focused: bool) {
    d.ui.begin(&crate::FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        time: t as _,
        mouse: Some(if inside {
            Vec2::new(180., 130.)
        } else {
            Vec2::new(1100., 600.)
        }),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    d.windows[0].configure_client(&mut d.ui, Rect::new(100., 50., 640., 480.), focused, false);
    d.ui.end();
}

#[test]
fn only_host_owned_views_receive_one_departure_after_a_click_then_motion_outside() {
    for track in [false, true] {
        let (mut d, id) = window();
        d.ui = Ui::new();
        assert!(d.window_command(id, 142, Command::EnableInput));
        assert!(d.window_command(id, 142, Command::EnableKeyboard));
        if track {
            view(&mut d).track_pointer_leave();
        }
        route(&mut d, 1, true, true, true);
        route(&mut d, 2, true, false, true);
        route(&mut d, 3, false, false, true);
        route(&mut d, 4, false, false, true);
        let mut mailbox = Mailbox::default();
        let mut next = || {
            d.poll_canvas_input(id, 142, &mut mailbox, None);
            mailbox.take(100)
        };
        assert_eq!(
            next().and_then(FrameInput::decode),
            Some(FrameInput::Press { x: 40, y: 20 })
        );
        assert_eq!(
            next().and_then(FrameInput::decode),
            Some(FrameInput::Release { x: 40, y: 20 })
        );
        assert_eq!(next(), track.then_some(NativeView::POINTER_LEAVE));
        assert_eq!(next(), None);
        assert!(orbita_abi::window::CanvasSample::decode(NativeView::POINTER_LEAVE).is_none());
        assert!(!mailbox.copy_permitted());
        route(&mut d, 5, true, false, true);
        assert_eq!(event(&mut d), Some(FrameInput::Move { x: 40, y: 20 }));
        route(&mut d, 6, true, false, false);
        assert_eq!(
            view(&mut d).take_action(),
            track.then_some(NativeView::POINTER_LEAVE)
        );
    }
}

#[test]
fn held_motion_outside_keeps_its_capture_and_releases_before_leaving() {
    let (mut d, id) = window();
    d.ui = Ui::new();
    assert!(d.window_command(id, 142, Command::EnableInput));
    view(&mut d).track_pointer_leave();
    route(&mut d, 1, true, true, true);
    assert!(matches!(event(&mut d), Some(FrameInput::Press { .. })));
    route(&mut d, 2, false, true, true);
    assert!(matches!(event(&mut d), Some(FrameInput::Move { .. })));
    assert!(view(&mut d).take_action().is_none());
    route(&mut d, 3, false, false, true);
    assert!(matches!(event(&mut d), Some(FrameInput::Release { .. })));
    assert_eq!(view(&mut d).take_action(), Some(NativeView::POINTER_LEAVE));
    assert!(view(&mut d).take_action().is_none());
}

#[test]
fn a_saturated_motion_queue_preserves_release_and_then_leaves_once() {
    let (mut d, _) = window();
    let v = view(&mut d);
    v.track_pointer_leave();
    for x in 0..31 {
        assert!(v.queue_input(FrameInput::Move { x, y: 2 }, true));
    }
    let release = FrameInput::Release { x: 30, y: 2 };
    assert!(v.queue_input(release, true));
    v.leave_pointer();
    v.leave_pointer();
    let mut inbox = Mailbox::default();
    for x in 0..31 {
        v.poll_events(&mut inbox, None);
        assert_eq!(
            inbox.take(0).and_then(FrameInput::decode),
            Some(FrameInput::Move { x, y: 2 })
        );
    }
    v.poll_events(&mut inbox, None);
    assert_eq!(inbox.take(0).and_then(FrameInput::decode), Some(release));
    v.poll_events(&mut inbox, None);
    assert_eq!(inbox.take(0), Some(NativeView::POINTER_LEAVE));
    v.poll_events(&mut inbox, None);
    assert_eq!(inbox.take(0), None);
}

#[test]
fn backpressure_never_coalesces_a_new_hover_into_the_last_move_before_departure() {
    let (mut d, _) = window();
    let v = view(&mut d);
    v.track_pointer_leave();
    for x in 0..31 {
        assert!(v.queue_input(FrameInput::Move { x, y: 2 }, true));
    }
    v.leave_pointer();
    let back = FrameInput::Move { x: 99, y: 2 };
    assert!(!v.queue_input(back, false));
    for x in 0..31 {
        assert_eq!(
            v.take_action().and_then(FrameInput::decode),
            Some(FrameInput::Move { x, y: 2 })
        );
    }
    assert!(v.queue_input(back, false));
    assert_eq!(v.take_action(), Some(NativeView::POINTER_LEAVE));
    assert_eq!(v.take_action().and_then(FrameInput::decode), Some(back));
}
