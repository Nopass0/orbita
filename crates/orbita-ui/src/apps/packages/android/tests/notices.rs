//! Exercise installation, the trusted sheet, and one-shot transport to the
//! same shell notification history used by the desktop and phone.
use super::*;
use crate::input::MouseButtons;
use orbita_apk::NotificationChange;

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/notices/Notices.apk");
const SRC: &str = "/home/user/Загрузки/Notices.apk";
const SENDER: &str = "dev.orbita.notices";

fn launch(cx: &mut AppCx) -> Packages {
    launch_sample(cx, APK, 13)
}

fn launch_sample(cx: &mut AppCx, bytes: &[u8], code: u16) -> Packages {
    cx.sys.write_file(SRC, bytes).unwrap();
    let mut packages = Packages::new(Some(SRC), cx.sys);
    let app = &mut packages.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 2.;
        app.event(cx, Event::Confirm);
    }
    cx.ui.now += 2.;
    assert!(cx.requests.iter().all(|r| matches!(r, Request::Notify(_))));
    cx.requests.clear();
    app.event(cx, Event::Click(1));
    assert_eq!(activity(&mut packages).notification_request(), Some(code));
    packages
}

fn activity(packages: &mut Packages) -> &mut Activity {
    let Page::Running { activity, .. } = &mut packages.android.page else {
        panic!("expected installed Activity");
    };
    activity
}

fn draw(app: &mut Android, cx: &mut AppCx, down: bool, confirm: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + 0.35,
        scale: 1.,
        mouse: Some(Vec2::new(if confirm { 350. } else { 130. }, 828.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn choose(packages: &mut Packages, cx: &mut AppCx, confirm: bool) {
    for down in [false, false, true, false] {
        draw(&mut packages.android, cx, down, confirm);
    }
}

fn token(cx: &mut AppCx) -> u64 {
    let Some(Request::AndroidNotices(wid, value)) = cx.requests.pop() else {
        panic!("expected a one-frame foreground notification batch")
    };
    assert_eq!(wid, cx.wid);
    assert!(cx.requests.is_empty());
    value
}

#[test]
fn a_real_permission_tap_authorizes_one_batch_and_blur_revokes_the_grant() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = launch(&mut cx);
    choose(&mut app, &mut cx, false);
    assert_eq!(activity(&mut app).views()[0].text, "Denied");
    assert!(cx.requests.is_empty());
    cx.ui.now += 1.;
    app.android.event(&mut cx, Event::Click(1));
    choose(&mut app, &mut cx, true);
    assert!(activity(&mut app).notifications_enabled());
    let ticket = token(&mut cx);
    assert!(app.take_android_notices(cx.sys, ticket ^ 1).is_none());
    let (sender, stamp, changes) = app.take_android_notices(cx.sys, ticket).unwrap();
    assert_eq!(sender, SENDER);
    assert!(app.android_is_sender(cx.sys, SENDER, stamp));
    assert!(!app.android_is_sender(cx.sys, "dev.orbita.other", stamp));
    assert!(
        matches!(&changes[..], [NotificationChange::Post { key, body, .. }]
        if key.id == 52 && &**body == "Ready for pickup")
    );
    assert!(app.take_android_notices(cx.sys, ticket).is_none());
    app.revoke_drop();
    assert!(!activity(&mut app).notifications_enabled());
}

#[test]
fn no_popup_grant_survives_policy_denial_blur_held_press_or_a_replaced_file() {
    for action in 0..5 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = launch(&mut cx);
        match action {
            0 => cx.settings.blocked_notices |= crate::shell::APK_NOTICES,
            1 => cx.focused = false,
            2 => app.revoke_drop(),
            3 => cx
                .sys
                .write_file(&installed_path(SENDER).unwrap(), b"changed")
                .unwrap(),
            _ => {
                draw(&mut app.android, &mut cx, true, true);
                draw(&mut app.android, &mut cx, true, true);
                draw(&mut app.android, &mut cx, false, true);
                assert!(cx.requests.is_empty());
                assert!(!activity(&mut app).notifications_enabled());
                continue;
            }
        }
        choose(&mut app, &mut cx, true);
        assert!(cx.requests.is_empty());
        if action == 3 {
            assert!(matches!(app.android.page, Page::Failed(Error::Changed)));
        } else {
            assert!(!activity(&mut app).notifications_enabled());
            if action == 0 {
                assert_eq!(activity(&mut app).views()[0].text, "Denied");
            }
        }
    }
}

#[test]
fn even_an_approved_batch_expires_on_a_new_frame_replacement_or_revocation() {
    for action in 0..3 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = launch(&mut cx);
        choose(&mut app, &mut cx, true);
        let ticket = token(&mut cx);
        match action {
            0 => draw(&mut app.android, &mut cx, false, true),
            1 => app.revoke_drop(),
            _ => cx
                .sys
                .write_file(&installed_path(SENDER).unwrap(), b"changed")
                .unwrap(),
        }
        assert!(app.take_android_notices(cx.sys, ticket).is_none());
    }
}

#[test]
fn real_windows_update_one_shell_record_and_cancel_only_their_own_messages() {
    for phone in [false, true] {
        let mut d = setup();
        if phone {
            d.enable_phone();
        }
        d.settings.look.animations = false;
        let mut requests = Vec::new();
        let mut packages = launch(&mut context(&mut d, &mut requests));
        activity(&mut packages)
            .notification_permission(true)
            .unwrap();
        let owner = d.open(AppKind::Packages, None);
        let index = d.windows.iter().position(|w| w.id == owner).unwrap();
        d.windows[index].app = App::Packages(packages);
        let frame = |d: &mut Desktop| {
            d.frame(&FrameInput {
                width: if phone { 480 } else { 1280 },
                height: if phone { 1040 } else { 800 },
                scale: 1.,
                time: d.ui.now + 1.,
                ..Default::default()
            });
        };
        let click = |d: &mut Desktop, button| {
            let App::Packages(packages) = &mut d.windows[index].app else {
                panic!()
            };
            activity(packages).click(button).unwrap();
            frame(d);
        };
        let records = |d: &Desktop| {
            d.notices
                .iter()
                .filter(|n| n.title == "dev.orbita.notices · Parcel")
                .map(|n| (n.id, n.text.clone()))
                .collect::<Vec<_>>()
        };
        frame(&mut d);
        let id = records(&d)[0].0;
        assert_eq!(records(&d), [(id, "Ready for pickup".into())]);
        click(&mut d, 2);
        assert_eq!(records(&d), [(id, "Parcel collected".into())]);
        click(&mut d, 3);
        assert!(records(&d).is_empty());
        click(&mut d, 1);
        assert_ne!(records(&d)[0].0, id);
        d.notify(Notice::new("Other", "Message", Status::Info));
        click(&mut d, 4);
        assert!(records(&d).is_empty());
        assert!(d.notices.iter().any(|n| n.title == "Other"));
    }
}

fn step(d: &mut Desktop, phone: bool, down: bool) {
    d.frame(&FrameInput {
        width: if phone { 480 } else { 1280 },
        height: if phone { 1040 } else { 800 },
        time: d.ui.now + 0.3,
        scale: 1.,
        mouse: Some(if phone {
            Vec2::new(180., 234.)
        } else {
            Vec2::new(1110., 77.)
        }),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
}

fn window(d: &mut Desktop, owner: u64) -> &mut Activity {
    let w = d.windows.iter_mut().find(|w| w.id == owner).unwrap();
    let App::Packages(packages) = &mut w.app else {
        panic!()
    };
    activity(packages)
}

fn pending_window(d: &mut Desktop, phone: bool) -> u64 {
    if phone {
        d.enable_phone();
    }
    d.settings.look.animations = false;
    let mut requests = Vec::new();
    let apk = include_bytes!("../../../../../../orbita-apk/tests/pending/Pending.apk");
    let mut packages = launch_sample(&mut context(d, &mut requests), apk, 35);
    activity(&mut packages)
        .notification_permission(true)
        .unwrap();
    let owner = d.open(AppKind::Packages, None);
    d.windows.iter_mut().find(|w| w.id == owner).unwrap().app = App::Packages(packages);
    step(d, phone, false);
    assert_eq!(window(d, owner).depth(), 1);
    assert!(
        d.notices
            .iter()
            .any(|n| n.title == "dev.orbita.pending · Order 24")
    );
    owner
}

#[test]
fn pending_intent_follows_a_real_desktop_banner_or_phone_history_tap() {
    for phone in [false, true] {
        let mut d = setup();
        let owner = pending_window(&mut d, phone);
        if phone {
            d.set_minimized(owner, true);
            d.show_center(false);
        }
        for down in [false, false, true, false] {
            step(&mut d, phone, down);
        }
        let app = window(&mut d, owner);
        assert_eq!(app.depth(), 2, "phone={phone}");
        assert_eq!(app.views()[0].text, "Order 24 ready");
        assert!(!app.notifications_enabled());
        assert_eq!(d.focused, Some(owner));
        assert!(
            !d.notices
                .iter()
                .any(|n| n.title == "dev.orbita.pending · Order 24")
        );
    }
}

#[test]
fn policy_revokes_grants_and_taps_on_replaced_or_closed_apps_are_inert() {
    for case in 0..3 {
        let mut d = setup();
        let owner = pending_window(&mut d, true);
        match case {
            0 => {
                d.notify(Notice::new("Download", "Done", Status::Info));
                d.settings.blocked_notices |= crate::shell::APK_NOTICES;
                step(&mut d, true, false);
                assert!(!window(&mut d, owner).notifications_enabled());
                assert_eq!(d.notices.len(), 1);
                assert_eq!(d.notices[0].title, "Download");
                d.settings.blocked_notices &= !crate::shell::APK_NOTICES;
                step(&mut d, true, false);
                assert_eq!(d.notices.len(), 1);
                assert!(!window(&mut d, owner).notifications_enabled());
                continue;
            }
            1 => {
                d.set_minimized(owner, true);
                d.sys
                    .write_file(
                        &installed_path("dev.orbita.pending").unwrap(),
                        b"replacement",
                    )
                    .unwrap();
            }
            _ => d.close(owner),
        }
        d.show_center(false);
        for down in [false, false, true, false] {
            step(&mut d, true, down);
        }
        assert_ne!(d.focused, Some(owner));
        if case == 1 {
            assert_eq!(window(&mut d, owner).depth(), 1);
        }
        assert!(
            d.notices
                .iter()
                .any(|n| n.title == "dev.orbita.pending · Order 24")
        );
    }
}

#[test]
fn system_shade_preserves_only_a_live_grant_and_discards_events_while_covered() {
    for change in 0..4 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = launch(&mut cx);
        choose(&mut app, &mut cx, true);
        let ticket = token(&mut cx);
        assert!(app.take_android_notices(cx.sys, ticket).is_some());
        assert!(activity(&mut app).notifications_enabled());
        cx.focused = false;
        activity(&mut app).click(2).unwrap();
        match change {
            1 => cx.settings.blocked_notices |= crate::shell::APK_NOTICES,
            2 => cx.sys.write_file(&installed_path(SENDER).unwrap(), b"changed").unwrap(),
            3 => app.revoke_drop(),
            _ => (),
        }
        app.android.notices.covered = true;
        app.android.collect_notices(&mut cx);
        app.android.notices.covered = false;
        assert_eq!(activity(&mut app).notifications_enabled(), change == 0);
        cx.focused = true;
        app.android.collect_notices(&mut cx);
        assert!(cx.requests.is_empty());
        if change == 0 {
            activity(&mut app).click(2).unwrap();
            app.android.collect_notices(&mut cx);
            let ticket = token(&mut cx);
            assert!(app.take_android_notices(cx.sys, ticket).is_some());
            cx.focused = false;
            app.android.collect_notices(&mut cx);
            assert!(!activity(&mut app).notifications_enabled());
        }
    }
}
