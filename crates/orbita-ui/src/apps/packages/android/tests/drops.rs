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
        width: 390, height: 620, time: cx.ui.now, scale: 1., ..Default::default()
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
