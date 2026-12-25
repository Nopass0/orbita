use super::*;

const READER: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/reader/Reader.apk");
const SOURCE_READER: &str = "/home/user/Загрузки/Reader.apk";
const TXT: &str = "/home/user/Загрузки/selection.txt";

fn run_receiver(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(TXT, b"first").unwrap();
    cx.sys.write_file(SOURCE_READER, READER).unwrap();
    let mut packages = Packages::new(Some(SOURCE_READER), cx.sys);
    assert!(!packages.accepts_drop());
    let app = &mut packages.android;
    app.poll(cx);
    cx.ui.now += 2.;
    app.event(cx, Event::Confirm);
    cx.ui.now += 2.;
    app.event(cx, Event::Confirm);
    cx.ui.now += 2.;
    assert!(packages.accepts_drop());
    packages
}

fn body(packages: &Packages) -> &str {
    let Page::Running { activity, .. } = &packages.android.page else {
        panic!("receiver is no longer active")
    };
    &activity.views()[1].text
}

fn open(offer: &mut Android, cx: &mut AppCx) {
    let area = Rect::new(0., 0., 390., 620.);
    cx.ui.begin(&FrameInput {
        width: 390,
        height: 620,
        time: cx.ui.now,
        scale: 1.,
        ..Default::default()
    });
    offer.share_ui(cx, area);
    cx.ui.end();
    cx.ui.now += 1.;
}

#[test]
fn android_drop_is_explicit_revocable_on_cancel_and_bound_to_the_exact_file() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = run_receiver(&mut cx);
    let paths = [TXT.into()];
    app.offer_drop(&paths, cx.sys).unwrap();
    assert!(!app.accepts_drop());
    app.android.resolve_drop(&mut cx, true);
    assert_eq!(body(&app), "Waiting for one file");
    open(&mut app.android, &mut cx);
    app.android.resolve_drop(&mut cx, false);
    assert_eq!(body(&app), "Waiting for one file");
    app.offer_drop(&paths, cx.sys).unwrap();
    open(&mut app.android, &mut cx);
    cx.sys.write_file(TXT, b"other").unwrap();
    app.android.resolve_drop(&mut cx, true);
    assert_eq!(body(&app), "Waiting for one file");
    app.offer_drop(&paths, cx.sys).unwrap();
    open(&mut app.android, &mut cx);
    cx.focused = false;
    app.android.resolve_drop(&mut cx, true);
    assert_eq!(body(&app), "Waiting for one file");
    cx.focused = true;
    app.android.resolve_drop(&mut cx, true);
    assert_eq!(body(&app), "other");
    assert!(app.accepts_drop());
    assert_eq!(cx.sys.read_file(TXT).unwrap(), b"other");
}

#[test]
fn android_drop_refuses_hidden_paths_multiple_files_and_changed_package() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = run_receiver(&mut cx);
    assert!(app.offer_drop(&[TXT.into(), TXT.into()], cx.sys).is_err());
    for p in [
        "/pkg/key.txt",
        "/home/user/.storage/note.txt",
        "/home/user/Android/note.txt",
        "/home/user/../user/config.txt",
        "/home/user/data.apk",
    ] {
        assert!(app.offer_drop(&[p.into()], cx.sys).is_err());
    }
    app.offer_drop(&[TXT.into()], cx.sys).unwrap();
    open(&mut app.android, &mut cx);
    let path = installed_path("dev.orbita.reader").unwrap();
    cx.sys.write_file(&path, COUNTER).unwrap();
    app.android.resolve_drop(&mut cx, true);
    assert_eq!(body(&app), "Waiting for one file");
    assert!(app.offer_drop(&[TXT.into()], cx.sys).is_err());
}

#[test]
fn desktop_drag_to_a_listener_needs_a_fresh_consent_tap_and_cannot_move_the_original() {
    use crate::input::{Key, KeyEvent, MouseButtons};
    use crate::ui::CursorKind;
    let mut d = setup();
    d.settings.look.animations = false;
    d.settings.dnd = true;
    let mut requests = Vec::new();
    let app = run_receiver(&mut context(&mut d, &mut requests));
    let folder = "/home/user/drop";
    let source = "/home/user/drop/little.txt";
    d.sys.mkdir(folder).unwrap();
    d.sys.write_file(source, b"copied once").unwrap();
    let depth = d.open_at(
        AppKind::Packages,
        None,
        Rect::new(840., 80., 520., 640.),
        false,
    );
    d.windows.iter_mut().find(|w| w.id == depth).unwrap().app = App::Packages(app);
    d.open_at(
        AppKind::Files,
        Some(folder),
        Rect::new(300., 80., 520., 520.),
        false,
    );
    let at = Vec2::new(364., 214.);
    let over = Vec2::new(1000., 371.);
    let apply = Vec2::new(1211., 531.);
    let pointer = |d: &mut Desktop, at: Vec2, down: bool, escape: bool| {
        let mut input = FrameInput {
            width: 1440,
            height: 900,
            scale: 1.,
            time: d.ui.now + 0.43,
            mouse: Some(at),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        };
        if escape {
            input.keys.push(KeyEvent {
                key: Key::Escape,
                down: true,
                mods: Default::default(),
            });
        }
        d.frame(&input);
    };
    let inspect = |d: &Desktop, expected_offer: bool, label: &str| {
        let w = d.windows.iter().find(|w| w.id == depth).unwrap();
        let App::Packages(app) = &w.app else { panic!() };
        assert_eq!(body(app), label);
        assert_eq!(app.android.offer.is_some(), expected_offer);
    };
    pointer(&mut d, at, false, false);
    for cancel in [true, false] {
        pointer(&mut d, at, false, false);
        pointer(&mut d, at, true, false);
        pointer(&mut d, over, true, false);
        assert_eq!(d.ui.cursor, CursorKind::Hand);
        inspect(&d, false, "Waiting for one file");
        pointer(&mut d, apply, false, cancel);
        inspect(&d, !cancel, "Waiting for one file");
    }
    for _ in 0..3 {
        pointer(&mut d, apply, false, false);
        inspect(&d, true, "Waiting for one file");
    }
    pointer(&mut d, apply, true, false);
    pointer(&mut d, apply, false, false);
    inspect(&d, false, "copied once");
    assert_eq!(d.sys.read_file(source).unwrap(), b"copied once");
}

#[test]
fn android_drop_reads_bounded_steps_and_revokes_on_cancel_focus_or_write() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = run_receiver(&mut cx);
    let expected = "Waiting for one file";
    let path = [TXT.into()];
    let mut bytes = alloc::vec![b'v'; orbita_apk::MAX_DROP_BYTES+1];
    cx.sys.write_file(TXT, &bytes).unwrap();
    assert!(app.offer_drop(&path, cx.sys).is_err());
    bytes.pop();
    cx.sys.write_file(TXT, &bytes).unwrap();
    for action in 0..4 {
        app.offer_drop(&path, cx.sys).unwrap();
        open(&mut app.android, &mut cx);
        app.android.resolve_drop(&mut cx, true);
        assert!(app.android.offer.is_some());
        assert_eq!(body(&app), expected);
        match action {
            0 => app.android.resolve_drop(&mut cx, false),
            1 => {
                cx.focused = false;
                open(&mut app.android, &mut cx);
                cx.focused = true;
            }
            2 => {
                // Same inode and byte count, new generation.
                bytes[3] = b'w';
                cx.sys.write_file(TXT, &bytes).unwrap();
                open(&mut app.android, &mut cx);
            }
            _ => app.revoke_drop(),
        }
        assert!(app.android.offer.is_none());
        assert_eq!(body(&app), expected);
    }
    app.offer_drop(&path, cx.sys).unwrap();
    open(&mut app.android, &mut cx);
    app.android.resolve_drop(&mut cx, true);
    // The example requests coerceToText; that API deliberately rejects
    // oversized text. No prefix or partially-updated label may survive.
    for _ in 1..64 {
        assert!(app.android.offer.is_some());
        assert_eq!(body(&app), expected);
        open(&mut app.android, &mut cx);
    }
    assert!(app.android.offer.is_none());
    assert_eq!(body(&app), expected);
    assert_eq!(cx.sys.read_file(TXT).unwrap(), bytes);
}

#[test]
fn android_drop_streams_an_actual_image_without_exposing_an_unconfirmed_prefix() {
    const PROGRAM: &[u8] =
        include_bytes!("../../../../../../orbita-apk/tests/inspector/Inspector.apk");
    const IMAGE: &[u8] = include_bytes!("../../../../../../../assets/wallpapers/glacier-arc.png");
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let source = "/home/user/Загрузки/Inspector.apk";
    let file = "/home/user/Загрузки/Glacier.png";
    cx.sys.write_file(source, PROGRAM).unwrap();
    cx.sys.write_file(file, IMAGE).unwrap();
    let mut app = Packages::new(Some(source), cx.sys);
    app.android.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.android.event(&mut cx, Event::Confirm);
    }
    cx.ui.now += 2.;
    assert!(app.accepts_drop());
    let window = d.open_at(
        AppKind::Packages,
        None,
        Rect::new(840., 80., 520., 640.),
        false,
    );
    d.windows.iter_mut().find(|w| w.id == window).unwrap().app = App::Packages(app);
    let other = d.open(AppKind::Editor, None);
    for interrupt in [true, false] {
        d.focus(window);
        let id = d.windows.iter().position(|w| w.id == window).unwrap();
        let mut receiver = d.windows.remove(id);
        let App::Packages(app) = &mut receiver.app else {
            panic!()
        };
        let mut cx = context(&mut d, &mut requests);
        app.offer_drop(&[file.into()], cx.sys).unwrap();
        open(&mut app.android, &mut cx);
        assert_eq!(body(app), "Waiting for one file");
        app.android.resolve_drop(&mut cx, true);
        if interrupt && IMAGE.len() > 64 * 1024 {
            assert!(app.android.offer.is_some());
            d.windows.push(receiver);
            d.focus(other);
            let App::Packages(app) = &d.windows.iter().find(|w| w.id == window).unwrap().app else {
                panic!()
            };
            assert!(app.android.offer.is_none());
            assert_eq!(body(app), "Waiting for one file");
            continue;
        }
        for _ in 1..IMAGE.len().div_ceil(64 * 1024) {
            assert!(app.android.offer.is_some());
            assert_eq!(body(app), "Waiting for one file");
            open(&mut app.android, &mut cx);
        }
        let Page::Running { activity, .. } = &app.android.page else {
            panic!()
        };
        let lines = activity.views();
        assert_eq!(lines[0].text, "PNG prefix");
        assert_eq!(lines[1].text, alloc::format!("{}", IMAGE.len()));
        assert_eq!(lines[2].text, "image/png");
        assert_eq!(cx.sys.read_file(file).unwrap(), IMAGE);
        break;
    }
}
