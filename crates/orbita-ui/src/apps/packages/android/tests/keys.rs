use super::*;
use crate::input::{KeyEvent, Modifiers};

const PAD: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/pad/Pad.apk");
const SRC: &str = "/home/user/Загрузки/Pad.apk";

fn open(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(SRC, PAD).unwrap();
    let mut p = Packages::new(Some(SRC), cx.sys);
    p.android.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        p.android.event(cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    assert!(matches!(p.android.page, Page::Running { .. }));
    p
}

fn key(key: Key, down: bool) -> KeyEvent {
    KeyEvent {
        key,
        down,
        mods: Modifiers::default(),
    }
}

fn send(app: &mut Android, cx: &mut AppCx, events: &[KeyEvent]) -> bool {
    cx.ui.begin(&FrameInput {
        time: cx.ui.now + 0.8,
        width: 480,
        height: 880,
        scale: 1.,
        keys: events.to_vec(),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    let handled = cx.ui.keys_taken;
    cx.ui.end();
    handled
}

fn label(app: &Android) -> &str {
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    activity.views()[0].text.as_str()
}

#[test]
fn hardware_keys_deliver_focused_events_but_never_shortcuts_or_typed_letters() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = open(&mut cx);
    let app = &mut packages.android;
    let before = String::from(label(app));
    let right = key(Key::Right, true);
    let release = key(Key::Right, false);
    let mut modified = right;
    modified.mods.ctrl = true;
    send(app, &mut cx, &[modified]);
    send(
        app,
        &mut cx,
        &[
            key(Key::Char('q'), true),
            key(Key::Super, true),
            key(Key::F(1), true),
        ],
    );
    assert_eq!(label(app), before);
    assert!(send(app, &mut cx, &[right]));
    assert!(label(app).contains("22") && label(app).ends_with('0'));
    assert!(send(app, &mut cx, &[right, right]));
    assert!(label(app).ends_with('2'));
    assert!(send(app, &mut cx, &[release]));
    assert!(label(app).ends_with('1'));
    let first = String::from(label(app));
    cx.focused = false;
    send(app, &mut cx, &[right]);
    cx.focused = true;
    send(app, &mut cx, &[release]);
    assert_eq!(label(app), first);
    assert!(send(
        app,
        &mut cx,
        &[key(Key::Enter, true), key(Key::Enter, false)]
    ));
    assert!(label(app).contains("66") && label(app).ends_with('2'));
}

#[test]
fn hardware_keys_reset_on_lock_and_require_the_current_installed_snapshot() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = open(&mut cx);
    let down = key(Key::Space, true);
    let release = key(Key::Space, false);
    assert!(send(&mut packages.android, &mut cx, &[down]));
    let first = String::from(label(&packages.android));
    packages.revoke_drop();
    send(&mut packages.android, &mut cx, &[release]);
    assert_eq!(label(&packages.android), first);
    cx.sys
        .write_file("/home/user/Android/dev.orbita.pad.apk", b"changed")
        .unwrap();
    send(&mut packages.android, &mut cx, &[down]);
    assert!(matches!(
        packages.android.page,
        Page::Failed(Error::Storage)
    ));
}
