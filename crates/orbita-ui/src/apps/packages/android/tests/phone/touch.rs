use super::*;

const APK: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/touch/Touch.apk");
const START: u32 = 0xffffcb78;
const ACTIVE: u32 = 0xff45e5c0;
const INK: u32 = 0xff91a6ff;

fn gesture(d: &Guest, captured: bool, scheduled: bool) -> Arc<Vec<u32>> {
    let Page::Running { activity, .. } = d.page() else {
        panic!("activity closed during pointer dispatch")
    };
    let id = activity.views()[2].identity();
    assert_eq!(activity.touch_captured(id), captured);
    assert_eq!(activity.posted_view(), scheduled.then_some(id));
    let frame = activity.drawing_image(id).unwrap();
    // The 394 × 252 logical area is reduced to the native pixel budget.
    assert_eq!(frame.dimensions(), (320, 204));
    frame.pixels()
}

#[test]
fn android_custom_view_draws_primary_gestures_in_local_pixels_and_cancels_crossing() {
    let mut d = Guest::open("/home/user/Ink.apk", APK);
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let index = |x: usize, y: usize| (y * 204 / 252) * 320 + (x * 320 / 394);
    let first = gesture(&d, false, false);
    assert_eq!(first[index(197, 126)], START);
    let point = |x, y| Some(Vec2::new(x, y));
    d.frame(point(110., 486.), true);
    let dot = gesture(&d, true, false);
    assert_eq!(dot[index(67, 68)], ACTIVE);
    d.frame(point(110., 486.), true);
    assert!(Arc::ptr_eq(&dot, &gesture(&d, true, false)));
    d.frame(point(110., 609.), true);
    let line = gesture(&d, true, false);
    assert_eq!(line[index(67, 191)], ACTIVE);
    assert_eq!(line[index(67, 120)], INK);
    d.frame(point(350., 609.), false);
    assert!(Arc::ptr_eq(&line, &gesture(&d, false, true)));
    d.settle();
    let end = gesture(&d, false, false);
    assert_eq!(end[index(307, 191)], START);
    assert_eq!(end[index(172, 191)], INK);
    d.tap(310., 706.);
    d.settle();
    assert_eq!(*first, *gesture(&d, false, false));
    d.frame(point(200., 530.), true);
    gesture(&d, true, false);
    d.frame(point(200., 706.), true);
    assert_eq!(*first, *gesture(&d, false, false));
    d.frame(point(200., 706.), false);
    // The pointer that left Ink did not press the Clear button.
    assert_eq!(*first, *gesture(&d, false, false));
}

#[test]
fn android_posted_frames_require_focused_visible_current_installation_and_one_tick() {
    let src = "/home/user/Ink.apk";
    let mut desktop = setup();
    desktop.sys.write_file(src, APK).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    cx.ui.begin(&FrameInput {
        width: 430,
        height: 820,
        time: 1.,
        scale: 1.,
        ..Default::default()
    });
    let mut app = Android::default();
    assert!(app.route(src, cx.sys));
    app.poll(&mut cx);
    let area = Rect::new(0., 0., 430., 820.);
    let inner = area.inset(cx.ui.views.packages.inset);
    let main = Rect::new(inner.x, inner.y + 54., inner.w, inner.h - 54.);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.sync_display(&cx, main);
        app.event(&mut cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    let pending = |app: &Android| {
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        activity.posted_view().is_some()
    };
    app.event(&mut cx, Event::Click(3));
    assert!(pending(&app));
    // No visible surface yet.
    app.paint_posted(&mut cx).unwrap();
    assert!(pending(&app));
    app.ui(&mut cx, area, false);
    cx.ui.end();
    assert!(!pending(&app));
    app.event(&mut cx, Event::Click(3));
    app.paint_posted(&mut cx).unwrap();
    assert!(pending(&app));
    cx.ui.now += 1.;
    cx.focused = false;
    app.paint_posted(&mut cx).unwrap();
    assert!(pending(&app));
    cx.focused = true;
    cx.sys
        .write_file("/home/user/Android/dev.orbita.touch.apk", b"changed")
        .unwrap();
    assert_eq!(app.paint_posted(&mut cx), Err(Error::Changed));
    assert!(pending(&app));
}
