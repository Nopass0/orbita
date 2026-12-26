//! Only the installed caller's current foreground click can enqueue.
use super::*;
use crate::input::MouseButtons;

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/fetch/Fetch.apk");
const SRC: &str = "/home/user/Загрузки/Fetch.apk";
const URL: &str = "https://example.org/get.apk";

fn launch(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(SRC, APK).unwrap();
    let mut packages = Packages::new(Some(SRC), cx.sys);
    let app = &mut packages.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.event(cx, Event::Confirm);
    }
    cx.ui.now += 2.;
    let Page::Running { activity, .. } = &mut app.page else {
        panic!("signed Fetch activity did not launch");
    };
    // The package manager already emitted its own install notification.
    assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
    cx.requests.clear();
    activity.replace_text(2, URL).unwrap();
    app.event(cx, Event::Click(3));
    assert!(app.link.is_some());
    assert!(app.approved_download.is_none());
    assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
    packages
}

fn choose(app: &mut Android, cx: &mut AppCx, confirm: bool) {
    for down in [false, false, true, false] {
        cx.ui.begin(&FrameInput {
            width: 480,
            height: 880,
            time: cx.ui.now + 0.35,
            scale: 1.,
            mouse: Some(Vec2::new(if confirm { 330. } else { 150. }, 571.)),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
        app.ui(cx, Rect::new(0., 0., 480., 880.), false);
        cx.ui.end();
    }
    assert!(app.link.is_none());
}

fn generation(cx: &mut AppCx) -> u64 {
    let Some(Request::AndroidDownload(wid, generation)) = cx.requests.pop() else {
        panic!("expected a single Android handoff")
    };
    assert_eq!(wid, cx.wid);
    assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
    generation
}

#[test]
fn apk_download_consent_is_single_use_and_bound_to_the_installed_caller() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = launch(&mut cx);
    choose(&mut packages.android, &mut cx, true);
    let id = generation(&mut cx);
    let grant = packages.take_android_download(cx.sys, id).unwrap();
    assert_eq!(grant.consume().as_str(), URL);
    assert!(packages.take_android_download(cx.sys, id).is_none());
    assert_eq!(cx.sys.android_catalog().unwrap().len(), 1);
}

#[test]
fn apk_download_cancel_or_focus_loss_or_package_change_cannot_start_a_request() {
    for case in 0..4 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut packages = launch(&mut cx);
        match case {
            0 => (),
            1 => cx.focused = false,
            2 => packages.revoke_drop(),
            _ => cx
                .sys
                .write_file(&installed_path("dev.orbita.fetch").unwrap(), b"updated")
                .unwrap(),
        }
        choose(&mut packages.android, &mut cx, case != 0);
        assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
        assert!(packages.android.approved_download.is_none());
    }
}

#[test]
fn apk_download_rechecks_the_generation_even_after_confirmation() {
    for case in 0..4 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut packages = launch(&mut cx);
        choose(&mut packages.android, &mut cx, true);
        let id = generation(&mut cx);
        match case {
            0 => packages.revoke_drop(),
            1 => cx
                .sys
                .write_file(&installed_path("dev.orbita.fetch").unwrap(), b"updated")
                .unwrap(),
            2 => assert!(
                packages
                    .take_android_download(cx.sys, id.wrapping_add(1))
                    .is_none()
            ),
            _ => {
                cx.ui.begin(&FrameInput {
                    width: 480,
                    height: 880,
                    time: cx.ui.now + 1.,
                    scale: 1.,
                    ..Default::default()
                });
                packages
                    .android
                    .ui(&mut cx, Rect::new(0., 0., 480., 880.), false);
                cx.ui.end();
            }
        }
        assert!(packages.take_android_download(cx.sys, id).is_none());
    }
}
