use super::*;
mod archive;
use crate::input::MouseButtons;

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/attach/Attachment.apk");
const PNG: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/counter/alias.png");
const AVI: &[u8] = include_bytes!("../../../video/spiral.avi");
const SOURCE_APK: &str = "/home/user/Загрузки/Attachment.apk";
const IMAGE: &str = "/home/user/Изображения/00-test.png";
const MOVIE: &str = "/home/user/Загрузки/00-test.avi";

fn open(cx: &mut AppCx) -> Packages {
    prepare(cx, APK)
}

fn prepare(cx: &mut AppCx, apk: &[u8]) -> Packages {
    for (path, bytes) in [(SOURCE_APK, apk), (IMAGE, PNG), (MOVIE, AVI)] {
        cx.sys.write_file(path, bytes).unwrap();
    }
    let mut p = Packages::new(Some(SOURCE_APK), cx.sys);
    p.android.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        p.android.event(cx, Event::Confirm);
    }
    assert!(matches!(p.android.page, Page::Running { .. }));
    p
}

fn frame(app: &mut Android, cx: &mut AppCx, down: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + 0.25,
        scale: 1.,
        mouse: Some(Vec2::new(190., 183.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn running(app: &Android) -> &Activity {
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    activity
}

fn offer(app: &mut Android, cx: &mut AppCx, video: bool) {
    choose(app, cx, if video { 3 } else { 2 }, video);
}

fn choose(app: &mut Android, cx: &mut AppCx, index: usize, video: bool) {
    cx.ui.now += 1.;
    app.event(cx, Event::Click(index));
    assert_eq!(
        running(app).media_request().unwrap().mime(),
        if video { "video/*" } else { "image/*" }
    );
    for _ in 0..7 {
        frame(app, cx, false);
    }
    assert!(app.picker.is_some());
    frame(app, cx, true);
    frame(app, cx, false);
    assert!(app.picker.is_none() && app.offer.is_some());
    frame(app, cx, false);
    // This is also where a trailing click during the transition would land.
    app.resolve_drop(cx, true);
    assert!(app.offer.is_some());
    cx.ui.now += 1.;
}

#[test]
fn native_picker_filters_by_mime_and_only_sends_after_second_confirmation() {
    let mut d = setup();
    let mut req = Vec::new();
    let mut cx = context(&mut d, &mut req);
    let mut p = open(&mut cx);
    let app = &mut p.android;
    offer(app, &mut cx, false);
    assert!(running(app).views()[1].text.is_empty());
    app.resolve_drop(&mut cx, true);
    assert!(app.offer.is_none());
    assert!(running(app).views()[0].text.starts_with("image/png"));
    assert!(running(app).views()[1].text.ends_with("137 · 80 · 78 · 71"));
    offer(app, &mut cx, true);
    for _ in 0..2 {
        app.resolve_drop(&mut cx, true);
        assert!(app.offer.is_some());
        assert!(running(app).views()[1].text.ends_with("137 · 80 · 78 · 71"));
    }
    app.resolve_drop(&mut cx, true);
    assert!(app.offer.is_none());
    assert!(running(app).views()[0].text.starts_with("video/x-msvideo"));
    assert!(running(app).views()[1].text.ends_with("82 · 73 · 70 · 70"));
    offer(app, &mut cx, false);
    app.resolve_drop(&mut cx, false);
    assert!(running(app).media_request().is_none());
    assert!(running(app).views()[1].text.is_empty());
}

#[test]
fn native_picker_discards_partial_reads_on_file_change_focus_loss_or_lock() {
    let mut d = setup();
    let mut req = Vec::new();
    let mut cx = context(&mut d, &mut req);
    let mut p = open(&mut cx);
    for event in 0..3 {
        offer(&mut p.android, &mut cx, true);
        p.android.resolve_drop(&mut cx, true);
        assert!(p.android.offer.is_some());
        match event {
            0 => {
                cx.sys.write_file(MOVIE, b"changed").unwrap();
                p.android.resolve_drop(&mut cx, true);
                cx.sys.write_file(MOVIE, AVI).unwrap();
            }
            1 => {
                cx.focused = false;
                frame(&mut p.android, &mut cx, false);
                cx.focused = true;
            }
            _ => p.revoke_drop(),
        }
        assert!(p.android.offer.is_none());
        assert!(running(&p.android).media_request().is_none());
        assert!(running(&p.android).views()[1].text.is_empty());
    }
}

const PREVIEW: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/preview/Preview.apk");
const GLACIER: &[u8] = include_bytes!("../../../../../../../assets/wallpapers/glacier-arc.png");

#[test]
fn image_view_and_bitmap_factory_share_the_real_worker_output_and_clear_on_blur() {
    let mut d = setup();
    let mut req = Vec::new();
    let mut cx = context(&mut d, &mut req);
    let mut p = prepare(&mut cx, PREVIEW);
    let app = &mut p.android;
    cx.sys.write_file(IMAGE, GLACIER).unwrap();
    for index in [1, 2] {
        choose(app, &mut cx, index, false);
        assert!(app.attachment.is_none());
        app.resolve_drop(&mut cx, true);
        assert!(app.attachment.is_none());
        for _ in 0..4 {
            frame(app, &mut cx, false);
        }
        assert!(app.offer.is_none());
        assert_eq!(
            running(app).media_view(),
            Some(running(app).views()[3].identity())
        );
        assert_eq!(app.attachment.as_ref().unwrap().1.dimensions(), (960, 540));
        if index == 2 {
            assert_eq!(running(app).views()[0].text, "960 × 540 · R 4");
        }
    }
    cx.focused = false;
    frame(app, &mut cx, false);
    assert!(app.attachment.is_none() && running(app).media_view().is_none());
    cx.focused = true;
    cx.sys
        .write_file(IMAGE, b"\x89PNG\r\n\x1a\ninvalid")
        .unwrap();
    choose(app, &mut cx, 2, false);
    app.resolve_drop(&mut cx, true);
    assert!(app.attachment.is_none() && running(app).media_view().is_none());
    assert!(app.offer.is_none());
}

#[test]
fn image_view_never_reuses_a_bitmap_after_user_lock_or_apk_replacement() {
    let mut d = setup();
    let mut req = Vec::new();
    let mut cx = context(&mut d, &mut req);
    let mut p = prepare(&mut cx, PREVIEW);
    choose(&mut p.android, &mut cx, 1, false);
    p.android.resolve_drop(&mut cx, true);
    assert_eq!(
        p.android.attachment.as_ref().unwrap().1.dimensions(),
        (128, 128)
    );
    p.revoke_drop();
    assert!(p.android.attachment.is_none());
    choose(&mut p.android, &mut cx, 2, false);
    p.android.resolve_drop(&mut cx, true);
    assert_eq!(running(&p.android).views()[0].text, "128 × 128 · R 0");
    cx.sys
        .write_file("/home/user/Android/dev.orbita.preview.apk", b"changed")
        .unwrap();
    frame(&mut p.android, &mut cx, false);
    assert!(p.android.attachment.is_none());
    assert!(matches!(p.android.page, Page::Failed(Error::Changed)));
}

#[test]
fn native_picker_confirms_a_document_before_disclosing_its_basename_or_bytes() {
    let mut d = setup();
    let mut req = Vec::new();
    let mut cx = context(&mut d, &mut req);
    let mut p = open(&mut cx);
    let app = &mut p.android;
    let file = "/home/user/Документы/00-Note.txt";
    let contents = b"Orbita\nLocal document\n";
    cx.sys.write_file(file, contents).unwrap();
    for allow in [false, true] {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Click(4));
        let request = running(app).media_request().unwrap();
        assert_eq!(request.mime(), "*/*");
        assert!(!request.accepts(orbita_apk::APK_MIME));
        for _ in 0..10 {
            frame(app, &mut cx, false);
        }
        frame(app, &mut cx, true);
        frame(app, &mut cx, false);
        assert!(app.offer.is_some());
        assert!(running(app).views()[5].text.is_empty());
        frame(app, &mut cx, false);
        cx.ui.now += 1.;
        app.resolve_drop(&mut cx, allow);
        assert!(app.offer.is_none() && running(app).media_request().is_none());
        if allow {
            let rows = running(app).views();
            assert!(rows[0].text.starts_with("text/plain · 22 "));
            assert!(rows[1].text.ends_with("79 · 114 · 98 · 105"));
            assert_eq!(rows[5].text, "00-Note.txt");
        } else {
            assert!(running(app).views()[1].text.is_empty());
            assert!(running(app).views()[5].text.is_empty());
        }
    }
    assert_eq!(cx.sys.read_file(file).unwrap(), contents);
}
