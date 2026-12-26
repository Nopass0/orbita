use super::*;
use crate::input::MouseButtons;

pub(super) const LINKS: &[u8] =
    include_bytes!("../../../../../../orbita-apk/tests/links/Links.apk");
const SRC: &str = "/home/user/Загрузки/Links.apk";
const URL: &str = "https://example.org/get.apk";

fn launch(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(SRC, LINKS).unwrap();
    let mut packages = Packages::new(Some(SRC), cx.sys);
    let app = &mut packages.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.event(cx, Event::Confirm);
    }
    cx.ui.now += 2.;
    assert!(matches!(app.page, Page::Running { .. }));
    packages
}

fn frame(app: &mut Android, cx: &mut AppCx, dt: f64, down: bool, point: Vec2) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + dt,
        scale: 1.,
        mouse: Some(point),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn opens<'a>(cx: &'a AppCx) -> Vec<&'a str> {
    cx.requests
        .iter()
        .filter_map(|r| match r {
            Request::Open(AppKind::Browser, Some(url)) => Some(url.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn click_cannot_navigate_on_initial_hold_or_after_cancel_or_lock() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = launch(&mut cx);
    let app = &mut packages.android;
    let point = Vec2::new(330., 567.);
    app.request_link(&mut cx, URL);
    frame(app, &mut cx, 0., false, point);
    frame(app, &mut cx, 0.29, true, point);
    frame(app, &mut cx, 1., false, point);
    assert!(app.link.is_some());
    assert!(opens(&cx).is_empty());
    app.event(&mut cx, Event::Confirm);
    app.event(&mut cx, Event::Click(3));
    assert!(opens(&cx).is_empty());
    for down in [false, true, false] {
        frame(app, &mut cx, 0.1, down, Vec2::new(150., 567.));
    }
    assert!(app.link.is_none());
    assert!(opens(&cx).is_empty());
    app.event(&mut cx, Event::Click(3));
    assert!(app.link.is_none());
    cx.ui.now += 2.;
    app.event(&mut cx, Event::Click(3));
    assert!(app.link.is_some());
    packages.revoke_drop();
    assert!(packages.android.link.is_none());
    assert!(opens(&cx).is_empty());
}

#[test]
fn foreground_approval_emits_the_exact_url_once_and_never_installs_anything_else() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = launch(&mut cx);
    let app = &mut packages.android;
    let point = Vec2::new(330., 567.);
    app.request_link(&mut cx, URL);
    for down in [false, false, true, false, false, true, false] {
        frame(app, &mut cx, 0.35, down, point);
    }
    assert_eq!(opens(&cx), [URL]);
    assert!(app.link.is_none());
    assert!(matches!(app.page, Page::Running { .. }));
    assert_eq!(cx.sys.android_catalog().unwrap().len(), 1);
}

#[test]
fn background_or_replacement_revokes_pending_navigation() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = launch(&mut cx);
    let app = &mut packages.android;
    let point = Vec2::new(330., 567.);
    app.event(&mut cx, Event::Click(3));
    assert!(app.link.is_some());
    cx.focused = false;
    frame(app, &mut cx, 1., false, point);
    assert!(app.link.is_none());
    cx.focused = true;
    cx.ui.now += 2.;
    app.event(&mut cx, Event::Click(3));
    assert!(app.link.is_some());
    cx.sys
        .write_file(&installed_path("dev.orbita.links").unwrap(), b"replaced")
        .unwrap();
    frame(app, &mut cx, 1., false, point);
    assert!(app.link.is_none());
    assert!(opens(&cx).is_empty());
}

#[test]
fn narrow_sheet_requires_scrolling_the_full_address_before_enabling_open() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = launch(&mut cx);
    let app = &mut packages.android;
    let url = alloc::format!("https://example.org/{}.apk?private=1", "a".repeat(1420));
    app.request_link(&mut cx, &url);
    let render = |app: &mut Android, cx: &mut AppCx, down: bool, scrolling: bool| {
        cx.ui.begin(&FrameInput {
            width: 300,
            height: 420,
            time: cx.ui.now + 0.5,
            scale: 1.,
            mouse: Some(if scrolling {
                Vec2::new(154., 198.)
            } else {
                Vec2::new(216., 366.)
            }),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            wheel: Vec2::new(0., if scrolling { 16384. } else { 0. }),
            ..Default::default()
        });
        app.ui(cx, Rect::new(0., 0., 300., 420.), false);
        cx.ui.end();
    };
    for down in [false, false, true, false] {
        render(app, &mut cx, down, false);
    }
    assert!(opens(&cx).is_empty());
    assert!(app.link.is_some());
    render(app, &mut cx, false, true);
    for down in [false, false, true, false] {
        render(app, &mut cx, down, false);
    }
    assert_eq!(opens(&cx), [url.as_str()]);
    assert!(app.link.is_none());
}

#[test]
fn webview_asks_before_starting_and_revokes_on_replacement_or_close() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let sample = include_bytes!("../../../../../../orbita-apk/tests/web/Web.apk");
    cx.sys.write_file(SRC, sample).unwrap();
    let mut packages = Packages::new(Some(SRC), cx.sys);
    let app = &mut packages.android;
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.event(&mut cx, Event::Confirm);
    }
    let point = Vec2::new(330., 583.);
    frame(app, &mut cx, 0., false, point);
    frame(app, &mut cx, 0.29, true, point);
    frame(app, &mut cx, 1., false, point);
    assert!(app.web.is_none() && app.web_prompt.is_some());
    for down in [false, true, false] {
        frame(app, &mut cx, 0.1, down, point);
    }
    assert!(app.web.is_some() && app.web_prompt.is_none());
    assert!(opens(&cx).is_empty());
    app.cancel_web(cx.sys);
    assert!(app.web.is_none());
    for down in [false, false, true, false] {
        frame(app, &mut cx, 0.5, down, point);
    }
    assert!(app.web.is_some());
    cx.sys
        .write_file(&installed_path("dev.orbita.web").unwrap(), b"changed")
        .unwrap();
    assert!(app.poll_web(cx.sys));
    assert!(app.web.is_none() && matches!(app.page, Page::Failed(Error::Storage)));
}
