use super::*;
use crate::{Vec2, apps::native::NativeView, gfx::bitmap::BitmapWallpaper, system::DemoSystem};
use alloc::{sync::Arc, vec, vec::Vec};

mod pointer_leave;

fn window() -> (Desktop, u64) {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.frame(&crate::FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        ..Default::default()
    });
    let wid = d.open_native_view("elf", true);
    let w = d.windows.last_mut().unwrap();
    w.owner = Some(142);
    let mut p = Vec::from(*b"OV02\x02");
    for s in [
        "Demo",
        r#"<video id="media">"#,
        ":root { padding: 0px; gap: 0px; } #media { height: 140px; object-fit: contain; }",
    ] {
        p.extend_from_slice(&(s.len() as u32).to_le_bytes());
        p.extend_from_slice(s.as_bytes());
    }
    p.push(0);
    let mut v = NativeView::parse(&p).unwrap();
    let px = BitmapWallpaper::from_window_rgb24(320, 200, &vec![10; 320 * 200 * 3]).unwrap();
    assert!(v.present_frame(Arc::new(px)));
    w.app = App::Native(v);
    (d, wid)
}

fn event(d: &mut Desktop) -> Option<FrameInput> {
    let App::Native(v) = &mut d.windows[0].app else {
        panic!()
    };
    v.take_action().and_then(FrameInput::decode)
}

#[test]
fn canvas_frame_wakes_a_parked_reader_once_with_the_original_input_time() {
    use crate::{Key, KeyEvent, Modifiers, view_updates::PasteError};
    use orbita_abi::window::{CanvasInput, CanvasKey};

    let (mut d, id) = window();
    d.settings.look.animations = false;
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(d.window_command(id, 142, Command::EnableKeyboard));
    let mut input = crate::FrameInput {
        width: 1280, height: 800, scale: 1., time: 1., ..Default::default()
    };
    let mut b = Mailbox::default();
    d.frame(&input);
    d.poll_canvas_input(id, 142, &mut b, None);
    assert!(matches!(b.take(1000).and_then(FrameInput::decode), Some(FrameInput::Resize { .. })));

    b.wait(1000, 5000);
    input.time = 2.;
    input.text = "Я".into();
    input.keys.push(KeyEvent {
        key: Key::Char('v'), down: true, mods: Modifiers { ctrl: true, ..Default::default() },
    });
    d.ui.clipboard.set_text("При вводе").unwrap();
    d.frame(&input);
    assert!(!b.ready(2000));
    d.poll_canvas_input(id, 142, &mut b, Some(1.75));
    assert!(b.ready(2000));
    assert_eq!(b.take(2000).and_then(CanvasInput::decode), Some(CanvasInput::Text('Я')));
    assert_eq!(b.take_paste(64), Err(PasteError::Unavailable));

    // The usual sync can refill after the slice, without repeating the key
    // or attributing its response to the next operation.
    d.ui.clipboard.set_text("Позже").unwrap();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    v.poll_events(&mut b, Some(1.75));
    assert_eq!(b.response_time(), Some(1.75));
    assert_eq!(b.response_time(), None);
    assert_eq!(b.take(2001).and_then(CanvasInput::decode), Some(CanvasInput::Key {
        key: CanvasKey::Letter('v'), ctrl: true, shift: false,
    }));
    assert_eq!(b.take_paste(64).as_deref(), Ok("При вводе"));
    assert_eq!(b.take_paste(64), Err(PasteError::Unavailable));
    d.poll_canvas_input(id, 142, &mut b, None);
    assert!(!b.ready(2002));
}

#[test]
fn early_canvas_handoff_preserves_both_edges_across_a_busy_mailbox() {
    let (mut d, id) = window();
    assert!(d.window_command(id, 142, Command::EnableInput));
    let press = FrameInput::Press { x: 7, y: 8 };
    let release = FrameInput::Release { x: 12, y: 9 };
    let mut b = Mailbox::default();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    assert!(v.queue_input(press, false));
    d.poll_canvas_input(id, 142, &mut b, Some(0.1));
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    assert!(v.queue_input(release, true));
    d.focused = None;
    d.poll_canvas_input(id, 142, &mut b, Some(0.2));
    assert_eq!(b.take(210), press.encode());
    assert_eq!(b.response_time(), Some(0.1));
    d.poll_canvas_input(id, 142, &mut b, Some(0.2));
    assert_eq!(b.take(220), release.encode());
    assert_eq!(b.response_time(), Some(0.2));
    d.poll_canvas_input(id, 142, &mut b, None);
    assert_eq!(b.take(230), None);
}

#[test]
fn canvas_handoff_checks_opt_in_window_owner_and_close_before_delivery() {
    let (mut d, id) = window();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    assert!(v.queue_input(FrameInput::Press { x: 5, y: 9 }, false));
    let mut b = Mailbox::default();
    d.poll_canvas_input(id, 142, &mut b, None);
    assert!(!b.ready(0));
    assert!(d.window_command(id, 142, Command::EnableInput));
    for (wid, owner) in [(id + 1, 142), (id, 143)] {
        let mut stale = Mailbox::default();
        d.poll_canvas_input(wid, owner, &mut stale, None);
        assert!(stale.closed());
    }
    d.poll_canvas_input(id, 142, &mut b, Some(0.5));
    assert!(b.ready(500) && !b.closed());
    d.close(id);
    d.poll_canvas_input(id, 142, &mut b, None);
    assert_eq!(b.take(501), FrameInput::Closed.encode());
    assert_eq!(b.response_time(), None);
    assert!(b.closed());
}

#[test]
fn only_the_owner_can_replace_or_hide_the_system_bar() {
    let (mut d, id) = window();
    let opt_in = Command::Decorations(Decorations::Client);
    assert!(!d.window_command(id, 143, opt_in));
    assert!(!d.window_command(id + 1, 142, opt_in));
    assert!(!d.windows[0].own_frame());
    assert!(d.window_command(id, 142, opt_in));
    assert!(d.windows[0].own_frame());
    assert!(d.window_command(id, 142, Command::Titlebar(20, 30, 60)));
    let bar = d.windows[0].drag_strip(Rect::new(0., 0., 640., 480.), 1.);
    assert_eq!(bar, Rect::new(60., 40., 460., 40.));
    assert!(d.window_command(id, 142, Command::Decorations(Decorations::System)));
    assert!(!d.windows[0].own_frame());
    assert!(d.window_command(id, 142, Command::Action(WindowAction::Close)));
    assert!(!d.window_command(id, 142, opt_in));
}

#[test]
fn size_hints_respect_the_work_area_and_only_settled_sizes_are_sent() {
    let (mut d, id) = window();
    assert!(d.window_command(id, 142, Command::Limits(320, 200, 640, 380)));
    assert!(!d.window_command(id, 142, Command::Limits(720, 200, 640, 380)));
    let r = Rect::new(0., 0., 300., 400.);
    assert_eq!(
        d.windows[0].size_range(1., 20., r),
        [300., 220., 300., 400.]
    );
    assert!(d.window_command(id, 142, Command::EnableInput));
    d.windows[0].configure_client(&mut d.ui, r, false, false);
    assert_eq!(event(&mut d), None);
    d.windows[0].configure_client(&mut d.ui, r, false, true);
    assert!(d.window_command(id, 142, Command::Action(WindowAction::Maximize)));
    let area = Rect::new(10., 10., 1240., 720.);
    for _ in 0..4 {
        d.windows[0].configure_client(&mut d.ui, area, false, true);
    }
    assert_eq!(
        event(&mut d),
        Some(FrameInput::Resize {
            width: 1240,
            height: 720,
            maximized: true
        })
    );
    assert_eq!(event(&mut d), None);
    assert!(d.window_command(id, 142, Command::Action(WindowAction::Restore)));
    assert!(!d.windows[0].maximized);
}

#[test]
fn moving_a_window_needs_a_live_press_and_returns_the_release() {
    let (mut d, id) = window();
    let move_window = Command::Action(WindowAction::Move);
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(!d.window_command(id, 142, move_window));
    let area = Rect::new(100., 50., 640., 480.);
    // Exercise the client without the previous desktop frame’s icon hit layers.
    d.ui = Ui::new();
    d.ui.begin(&crate::FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        time: 1.,
        mouse: Some(Vec2::new(180., 130.)),
        buttons: MouseButtons(MouseButtons::LEFT),
        ..Default::default()
    });
    d.windows[0].configure_client(&mut d.ui, area, true, false);
    assert_eq!(event(&mut d), Some(FrameInput::Press { x: 40, y: 20 }));
    assert!(d.window_command(id, 142, move_window));
    assert!(!d.window_command(id, 142, move_window));
    d.ui.mouse = Vec2::new(1100., 600.);
    d.windows[0].configure_client(&mut d.ui, area, false, false);
    assert_eq!(event(&mut d), Some(FrameInput::Release { x: 40, y: 20 }));
    assert_eq!(event(&mut d), None);
    d.ui.end();
}


#[test]
fn captured_path_survives_backpressure_without_losing_its_endpoints() {
    let (mut d, _) = window();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    let point = |x: u16| FrameInput::Move { x, y: (x * 7) % 120 };
    for x in 0..10 { assert!(v.queue_input(point(x), false)); }
    assert_eq!(v.take_action().and_then(FrameInput::decode), Some(point(9)));
    assert!(v.take_action().is_none());

    let press = FrameInput::Press { x: 0, y: 0 };
    assert!(v.queue_input(press, false));
    for x in 1..100 { assert!(v.queue_input(point(x), true)); }
    let release = FrameInput::Release { x: 100, y: 1 };
    assert!(v.queue_input(release, true));
    assert_eq!(event(&mut d), Some(press));
    for x in 1..30 { assert_eq!(event(&mut d), Some(point(x))); }
    assert_eq!(event(&mut d), Some(point(99)));
    assert_eq!(event(&mut d), Some(release));
    assert_eq!(event(&mut d), None);
}

#[test]
fn canvas_keys_require_owner_opt_in_and_unclaimed_focus() {
    use crate::{Key, KeyEvent, Modifiers};
    use orbita_abi::window::{CanvasInput, CanvasKey};

    let (mut d, id) = window();
    let area = Rect::new(0., 0., 320., 200.);
    d.ui = Ui::new();
    let mut keys = crate::FrameInput { text: "Ё?🛸".into(), ..Default::default() };
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    for (key, mods, down) in [
        (Key::Char('a'), Modifiers::default(), true),
        (Key::Char('c'), ctrl, false),
        (Key::Left, Modifiers { logo: true, ..ctrl }, true),
        (Key::Tab, Modifiers { alt: true, ..ctrl }, true),
        (Key::Backspace, Modifiers::default(), true),
        (Key::Char('s'), ctrl, true),
    ] { keys.keys.push(KeyEvent { key, down, mods }); }
    d.ui.begin(&keys);
    assert!(!d.window_command(id, 142, Command::EnableKeyboard));
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(!d.window_command(id, 143, Command::EnableKeyboard));
    d.windows[0].configure_client(&mut d.ui, area, true, false);
    assert!(d.window_command(id, 142, Command::EnableKeyboard));
    d.windows[0].configure_client(&mut d.ui, area, false, false);
    d.ui.keys_taken = true;
    d.windows[0].configure_client(&mut d.ui, area, true, false);
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    assert!(v.take_action().is_none());
    d.ui.keys_taken = false;
    d.windows[0].configure_client(&mut d.ui, area, true, false);
    assert!(d.ui.keys_taken);
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    for expected in [
        CanvasInput::Text('Ё'),
        CanvasInput::Text('?'),
        CanvasInput::Text('🛸'),
        CanvasInput::Key { key: CanvasKey::Backspace, ctrl: false, shift: false },
        CanvasInput::Key { key: CanvasKey::Letter('s'), ctrl: true, shift: false },
    ] {
        assert_eq!(v.take_action().and_then(CanvasInput::decode), Some(expected));
    }
    assert!(v.take_action().is_none());
    d.ui.end();
}

#[test]
fn slow_frame_keeps_layout_text_before_after_enter_and_before_save() {
    use crate::input::{layout_shortcut::{KeyboardLayout, LayoutShortcut},
                       session_layouts::SessionLayouts, set1::KeyDecoder};
    use orbita_abi::window::{CanvasInput, CanvasKey};
    let (mut d, id) = window();
    let mut keys = KeyDecoder::new();
    let mut input = crate::FrameInput::default();
    let mut external = SessionLayouts::default();
    let mut layout = KeyboardLayout::Russian;
    // Shift+F, Enter, space, D, Ctrl+S. The last modifier is still held.
    for sc in [0x2a, 0x21, 0xa1, 0xaa, 0x1c, 0x9c, 0x39, 0xb9, 0x20, 0xa0, 0x1d, 0x1f] {
        keys.feed(sc, &mut input.keys, &mut input.text, &mut layout, &mut external,
                  LayoutShortcut::default());
    }
    input.mods = keys.mods.logical();
    assert!(input.mods.ctrl);
    assert_eq!(input.text, "А в");
    d.ui = Ui::new();
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(d.window_command(id, 142, Command::EnableKeyboard));
    d.ui.begin(&input);
    d.windows[0].configure_client(&mut d.ui, Rect::new(0., 0., 320., 200.), true, false);
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    for expected in [
        CanvasInput::Text('А'),
        CanvasInput::Key { key: CanvasKey::Enter, ctrl: false, shift: false },
        CanvasInput::Text(' '),
        CanvasInput::Text('в'),
        CanvasInput::Key { key: CanvasKey::Letter('s'), ctrl: true, shift: false },
    ] {
        assert_eq!(v.take_action().and_then(CanvasInput::decode), Some(expected));
    }
    assert!(v.take_action().is_none());
    d.ui.end();
}

#[test]
fn paste_uses_the_focused_keypress_snapshot_even_when_the_job_is_delayed() {
    use crate::{Key, KeyEvent, Modifiers, view_updates::{Mailbox, PasteError}};
    let (mut d, id) = window();
    let area = Rect::new(0., 0., 320., 200.);
    d.ui = Ui::new();
    let mut keys = crate::FrameInput::default();
    let mods = Modifiers { ctrl: true, ..Default::default() };
    for c in ['v','c','x','o'] {
        keys.keys.push(KeyEvent { key: Key::Char(c), down: true, mods });
    }
    d.ui.begin(&keys);
    d.ui.clipboard.set_text("Начало").unwrap();
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(d.window_command(id, 142, Command::EnableKeyboard));
    d.windows[0].configure_client(&mut d.ui, area, false, false);
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    assert!(v.take_client_event().is_none());
    d.windows[0].configure_client(&mut d.ui, area, true, false);
    d.ui.clipboard.set_text("Later").unwrap();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    let mut b = Mailbox::default();
    b.poll_client(None,||v.take_client_event());
    b.take(1).unwrap();
    assert_eq!(b.take_paste(16).as_deref(),Ok("Начало"));
    assert_eq!(b.take_paste(16),Err(PasteError::Unavailable));
    for allowed in [true,true,false] {
        b.poll_client(None,||v.take_client_event());
        b.take(2).unwrap();
        assert_eq!(b.copy_permitted(),allowed);
    }
    assert!(v.take_action().is_none());
    d.ui.end();
}

#[test]
fn screenshot_paste_is_armed_only_for_a_pinned_focused_canvas_and_dies_on_blur() {
    use crate::{Key, KeyEvent, Modifiers, view_updates::{Mailbox, PasteError}};
    let (mut d, id) = window();
    d.focus(id);
    let area = Rect::new(0., 0., 320., 200.);
    d.ui = Ui::new();
    let mods = Modifiers { ctrl: true, shift: true, ..Default::default() };
    let mut input = crate::FrameInput::default();
    input.keys.push(KeyEvent { key: Key::Char('v'), down: true, mods });
    let image = crate::screenshot::SoftwareFrame::new(&[0x123456], 1, 1, 1)
        .unwrap().capture((0., 0.), (1., 1.), 1.).unwrap();
    d.ui.clipboard.set_capture_png(&image).unwrap();
    let size = d.ui.clipboard.png().unwrap().len();
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(d.window_command(id, 142, Command::EnableKeyboard));
    let route = |d: &mut Desktop, trusted: bool| {
        d.ui.begin(&input);
        if trusted {
            d.bind_paint_paste(id, 142);
        }
        d.windows[0].configure_client(&mut d.ui, area, true, false);
        let mut b = Mailbox::default();
        d.poll_canvas_input(id, 142, &mut b, None);
        b.take(1).unwrap();
        d.ui.end();
        b
    };
    assert_eq!(route(&mut d, false).paste_png_len(142, id), None);
    d.bind_paint_paste(id, 144);
    assert_eq!(route(&mut d, false).paste_png_len(142, id), None);
    let mut b = route(&mut d, true);
    assert_eq!(b.paste_png_len(142, id), Some(size));
    d.set_active_window(None);
    d.focus(id);
    d.bind_paint_paste(id, 142);
    assert_eq!(b.take_paste_png(142, id, size), Err(PasteError::Unavailable));
    let mut b = route(&mut d, true);
    assert_eq!(b.paste_png_len(142, id), Some(size));
    d.center_open = true;
    d.bind_paint_paste(id, 142);
    assert_eq!(b.take_paste_png(142, id, size), Err(PasteError::Unavailable));
    d.center_open = false;
    let mut b = route(&mut d, true);
    assert_eq!(b.paste_png_len(142, id), Some(size));
    assert_eq!(b.take_paste_png(142, id, size).unwrap().as_slice(), d.ui.clipboard.png().unwrap());
}

#[test]
fn first_buffer_must_not_undo_the_clients_minimum_before_configure() {
    let (mut d, id) = window();
    d.settings.look.animations = false;
    let input = crate::FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        ..Default::default()
    };
    let publish = |d: &mut Desktop, h: u64| {
        let App::Native(v) = &mut d.windows[0].app else { panic!() };
        let px = BitmapWallpaper::from_window_rgb24(
            720, h, &vec![10; 720 * h as usize * 3],
        ).unwrap();
        assert!(v.present_frame(Arc::new(px)));
    };
    // A real Qt window delivers an initial 720x500 buffer, then publishes
    // limits and a 720x504 buffer. Fit only once, respecting those hints.
    d.windows[0].rect = Rect::new(64., 72., 720., 600.);
    publish(&mut d, 500);
    assert!(d.window_command(id, 142, Command::EnableInput));
    assert!(d.window_command(id, 142, Command::Decorations(Decorations::Client)));
    assert!(d.window_command(id, 142, Command::Limits(380, 504, 8192, 8192)));
    d.frame(&input);
    assert_eq!(d.windows[0].rect, Rect::new(64., 72., 720., 504.));
    assert_eq!(event(&mut d), Some(FrameInput::Resize {
        width: 720, height: 504, maximized: false,
    }));
    publish(&mut d, 504);
    let frame = d.frame(&input);
    let drawn = frame.previews.iter().find(|p| p.stream.is_some()).unwrap();
    assert_eq!(drawn.card, [64, 72, 720, 504]);
    assert_eq!(drawn.image.dimensions(), (720, 504));
    assert_eq!(event(&mut d), None);
}

#[test]
fn first_fit_scales_client_width_limits_and_preserves_a_small_screen() {
    let (mut d, id) = window();
    assert!(d.window_command(id, 142, Command::Limits(1000, 100, 0, 0)));
    let work = Rect::new(0., 0., 1100., 640.);
    let w = &mut d.windows[0];
    w.rect = Rect::new(0., 0., 700., 280.);
    w.fit_media_once(30., 2., work);
    // The 320x200 media would fit in 400x250 logical pixels before
    // applying the client's minimum 1000 physical pixels.
    assert_eq!(w.rect, Rect::new(0., 0., 500., 280.));
    w.fit_media = true;
    w.rect = Rect::new(0., 0., 310., 180.);
    w.fit_media_once(30., 1., w.rect);
    assert_eq!(w.rect, Rect::new(0., 0., 310., 180.));
}

#[test]
fn desktop_shortcuts_never_replay_text_or_paste_across_window_owners() {
    use crate::input::{
        layout_shortcut::{KeyboardLayout, LayoutShortcut},
        set1::KeyDecoder,
    };
    use crate::view_updates::Mailbox;
    use orbita_abi::window::{CanvasInput, CanvasKey};

    const TYPE_F: &[u8] = &[0x1e, 0x9e]; // ф
    const TYPE_YA: &[u8] = &[0x2c, 0xac]; // я
    const PASTE: &[u8] = &[0x1d, 0x2f, 0xaf, 0x9d];
    const SWITCH: &[u8] = &[0x38, 0x0f, 0x8f, 0xb8];
    const CTRL_W: &[u8] = &[0x1d, 0x11, 0x91, 0x9d];
    const ALT_F4: &[u8] = &[0x38, 0x3e, 0xbe, 0xb8];
    const SUPER: &[u8] = &[0xe0, 0x5b, 0xe0, 0xdb];

    fn frame(d: &mut Desktop, groups: &[&[u8]]) {
        let mut input = crate::FrameInput {
            width: 1280, height: 800, scale: 1., time: d.ui.now + 1., ..Default::default()
        };
        let mut decoder = KeyDecoder::new();
        for &sc in groups.iter().copied().flatten() {
            decoder.feed(
                sc, &mut input.keys, &mut input.text, &mut d.settings.keyboard_layout,
                &mut d.session_keyboard_layout, LayoutShortcut::default(),
            );
        }
        input.mods = decoder.mods.logical();
        d.frame(&input);
    }

    fn keyboard(d: &mut Desktop) -> Vec<(u32, CanvasInput, Option<alloc::string::String>)> {
        let mut received = Vec::new();
        for w in &mut d.windows {
            let App::Native(v) = &mut w.app else { panic!() };
            let mut mailbox = Mailbox::default();
            while let Some(event) = v.take_client_event() {
                mailbox.poll_client(None, || Some(event));
                let input = CanvasInput::decode(mailbox.take(1).unwrap()).unwrap();
                if !matches!(input, CanvasInput::Frame(_)) {
                    received.push((w.owner.unwrap(), input, mailbox.take_paste(64).ok()));
                }
            }
        }
        received
    }

    for shortcut in [SWITCH, CTRL_W, ALT_F4] {
        let (mut d, b) = window();
        d.settings.look.animations = false;
        d.settings.keyboard_layout = KeyboardLayout::Russian;
        let a = d.open_native_view("elf", true);
        let w = d.windows.last_mut().unwrap();
        w.owner = Some(143);
        w.app = window().0.windows.pop().unwrap().app;
        for (id, owner) in [(a, 143), (b, 142)] {
            assert!(d.window_command(id, owner, Command::EnableInput));
            assert!(d.window_command(id, owner, Command::EnableKeyboard));
        }
        d.ui.clipboard.set_text("Секрет").unwrap();
        if shortcut == SWITCH {
            // Returning to A must not give it the input typed while B had focus.
            frame(&mut d, &[SWITCH, TYPE_F, PASTE, SWITCH]);
            assert_eq!(d.focused, Some(a));
            assert_eq!(keyboard(&mut d), vec![]);
        }
        frame(&mut d, &[TYPE_F, PASTE, shortcut, TYPE_YA]);
        assert_eq!(d.focused, Some(b));
        assert_eq!(keyboard(&mut d), vec![]);

        // An ordinary frame still delivers the layout text and paste in order.
        frame(&mut d, &[TYPE_F, PASTE, TYPE_YA]);
        let paste = CanvasInput::Key { key: CanvasKey::Letter('v'), ctrl: true, shift: false };
        assert_eq!(keyboard(&mut d), vec![
            (142, CanvasInput::Text('ф'), None),
            (142, paste, Some("Секрет".into())),
            (142, CanvasInput::Text('я'), None),
        ]);
        if shortcut == SWITCH {
            frame(&mut d, &[SUPER, TYPE_F]);
            assert!(d.launcher.open);
            assert_eq!(d.launcher.search.text, "ф");
            assert_eq!(keyboard(&mut d), vec![]);
        } else {
            // Alt+Tab with only one window left never changes the recipient.
            frame(&mut d, &[TYPE_F, SWITCH, TYPE_YA]);
            assert_eq!(keyboard(&mut d), vec![
                (142, CanvasInput::Text('ф'), None),
                (142, CanvasInput::Text('я'), None),
            ]);
        }
    }
}

#[test]
fn pressure_is_opt_in_and_stationary_contact_updates_reach_only_the_owner() {
    use orbita_abi::window::{CanvasInput, CanvasSample};

    for enabled in [false, true] {
        let (mut d, id) = window();
        assert!(!d.window_command(id, 142, Command::EnablePressure));
        assert!(d.window_command(id, 142, Command::EnableInput));
        assert!(!d.window_command(id, 143, Command::EnablePressure));
        if enabled {
            assert!(d.window_command(id, 142, Command::EnablePressure));
        }
        d.ui = Ui::new();
        let mut b = Mailbox::default();
        let mut step = |x: u16, left, pressure, focus| {
            d.ui.begin(&crate::FrameInput {
                width: 1280, height: 800, scale: 1., time: 1.,
                mouse: Some(Vec2::new(f32::from(x), 80.)),
                pen_pressure: pressure,
                buttons: MouseButtons(if left { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
            d.windows[0].configure_client(&mut d.ui, Rect::new(0., 0., 320., 200.), focus, false);
            d.ui.end();
            d.poll_canvas_input(id, 142, &mut b, Some(1.));
            b.take(1000).and_then(CanvasSample::decode)
        };
        let expect = |frame, pressure| Some(CanvasSample { input: CanvasInput::Frame(frame), pressure });
        assert_eq!(step(45, false, Some(123), true),
            expect(FrameInput::Move { x: 45, y: 80 }, None));
        assert_eq!(step(45, true, Some(0), true),
            expect(FrameInput::Press { x: 45, y: 80 }, enabled.then_some(0)));
        let changed = expect(FrameInput::Move { x: 45, y: 80 }, Some(65432));
        assert_eq!(step(45, true, Some(65432), true), if enabled { changed } else { None });
        assert_eq!(step(45, true, Some(65432), true), None);
        assert_eq!(step(49, true, Some(200), true),
            expect(FrameInput::Move { x: 49, y: 80 }, enabled.then_some(200)));
        assert_eq!(step(90, true, Some(555), false),
            expect(FrameInput::Release { x: 49, y: 80 }, None));
        assert_eq!(step(90, false, None, false), None);
        assert_eq!(step(40, true, Some(8192), true),
            expect(FrameInput::Press { x: 40, y: 80 }, enabled.then_some(8192)));
        if enabled {
            // A reset while a second device keeps LEFT held.
            assert_eq!(step(120, true, None, true),
                expect(FrameInput::Release { x: 40, y: 80 }, None));
            assert_eq!(step(120, false, None, true),
                expect(FrameInput::Move { x: 120, y: 80 }, None));
        } else {
            assert_eq!(step(120, false, None, true),
                expect(FrameInput::Release { x: 120, y: 80 }, None));
        }
        assert_eq!(step(130, true, None, true),
            expect(FrameInput::Press { x: 130, y: 80 }, None));
        assert_eq!(step(140, true, Some(111), true),
            expect(FrameInput::Move { x: 140, y: 80 }, None));
    }
}

#[test]
fn pen_backpressure_keeps_each_measurement_with_its_point_and_reserves_release() {
    use orbita_abi::window::{CanvasInput, CanvasSample};
    let (mut d, _) = window();
    let App::Native(v) = &mut d.windows[0].app else { panic!() };
    let press = FrameInput::Press { x: 0, y: 5 };
    assert!(v.queue_sample(press, false, Some(100)));
    for x in 1..100 {
        assert!(v.queue_sample(FrameInput::Move { x, y: 5 }, true, Some(100 + x)));
    }
    let release = FrameInput::Release { x: 99, y: 5 };
    assert!(v.queue_input(release, true));
    for x in (0..30).chain([99]) {
        let event = if x == 0 { press } else { FrameInput::Move { x, y: 5 } };
        assert_eq!(v.take_action().and_then(CanvasSample::decode),
            Some(CanvasSample { input: CanvasInput::Frame(event), pressure: Some(100 + x) }));
    }
    assert_eq!(v.take_action(), release.encode());
    assert!(v.take_action().is_none());
}

#[test]
fn delayed_office_frames_keep_the_document_formulas_and_save_in_order() {
    use crate::{Key, KeyEvent, Modifiers, view_updates::Mailbox};
    use orbita_abi::window::{CanvasInput, CanvasKey};
    let (mut desktop, _) = window();
    let App::Native(view) = &mut desktop.windows[0].app else { panic!() };
    let mut expected = Vec::new();
    for line in [
        "North Harbor", "Daily report", "Morning and evening departures",
        "=IF(B1<B2,\"OK\",1/0)", "=COUNTIF(B1:B2,\">=20\")", "=B1<B2",
        "Следующий рейс — утром",
    ] {
        let mut frame = crate::FrameInput { text: line.into(), ..Default::default() };
        frame.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
        view.canvas_keyboard(&frame, "");
        expected.extend(line.chars().map(CanvasInput::Text));
        expected.push(CanvasInput::Key { key: CanvasKey::Enter, ctrl: false, shift: false });
    }
    let save = KeyEvent {
        key: Key::Char('s'), down: true, mods: Modifiers { ctrl: true, ..Default::default() },
    };
    view.canvas_keyboard(&crate::FrameInput { keys: vec![save], ..Default::default() }, "");
    expected.push(CanvasInput::Key { key: CanvasKey::Letter('s'), ctrl: true, shift: false });
    let mut mailbox = Mailbox::default();
    for input in expected {
        view.poll_events(&mut mailbox, None);
        assert_eq!(mailbox.take(0).and_then(CanvasInput::decode), Some(input));
    }
    assert!(view.take_action().is_none());
    assert_eq!(mailbox.take(0), None);
}

#[test]
fn canvas_text_capacity_does_not_replace_pointer_capture_or_multiply_clipboard_grants() {
    use crate::{Key, KeyEvent, Modifiers, view_updates::{Mailbox, PasteError}};
    use orbita_abi::window::{CanvasInput, CanvasKey};
    let (mut desktop, _) = window();
    let App::Native(view) = &mut desktop.windows[0].app else { panic!() };
    let press = FrameInput::Press { x: 9, y: 4 };
    let release = FrameInput::Release { x: 11, y: 7 };
    assert!(view.queue_input(press, false));
    view.canvas_keyboard(&crate::FrameInput {
        text: "Ж".repeat(257), ..Default::default()
    }, "");
    let mut paste = crate::FrameInput::default();
    for _ in 0..32 {
        paste.keys.push(KeyEvent {
            key: Key::Char('v'), down: true, mods: Modifiers { ctrl: true, ..Default::default() },
        });
    }
    view.canvas_keyboard(&paste, "слово");
    assert!(view.queue_input(release, true));
    let mut mailbox = Mailbox::default();
    assert_eq!(view.take_action(), press.encode());
    for _ in 0..256 {
        view.poll_events(&mut mailbox, None);
        assert_eq!(mailbox.take(0), CanvasInput::Text('Ж').encode());
        assert_eq!(mailbox.take_paste(64), Err(PasteError::Unavailable));
    }
    for _ in 0..30 {
        view.poll_events(&mut mailbox, None);
        assert_eq!(mailbox.take(0), CanvasInput::Key {
            key: CanvasKey::Letter('v'), ctrl: true, shift: false
        }.encode());
        assert_eq!(mailbox.take_paste(64).as_deref(), Ok("слово"));
        assert_eq!(mailbox.take_paste(64), Err(PasteError::Unavailable));
    }
    assert_eq!(view.take_action(), release.encode());
    assert_eq!(view.take_action(), None);
}
