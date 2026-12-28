//! One volume, two real desktop homes and the same signed APKs. Keep a few
//! old requests alive deliberately, even though switching normally closes UI.
use super::*;
use crate::{
    shell::{Settings, Stats},
    system::ShellPort,
};

const JOT: &str = "/home/user/Android/dev.orbita.jot.apk";
const UPDATE: &str = "/home/user/update.apk";
const V1: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/jot/Jot-v1.apk");
const V2: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/jot/Jot-v2.apk");

fn signed_in<T>(sys: &mut ShellPort, user: u8, run: impl FnOnce(&mut AppCx) -> T) -> T {
    sys.fs
        .select_desktop_home(1000 + u32::from(user), [user; 16], false)
        .unwrap();
    let mut cx = AppCx {
        ui: &mut Ui::new(),
        sys,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
        focused: true,
        wid: 55,
    };
    cx.settings.language = Language::English;
    run(&mut cx)
}

fn review(cx: &mut AppCx, source: &str) -> Android {
    let mut app = Packages::new(Some(source), cx.sys).android;
    app.poll(cx);
    if matches!(app.page, Page::Loading(_)) {
        app.poll(cx);
    }
    assert!(matches!(app.page, Page::Review { .. }));
    cx.ui.now += 1.;
    app
}

fn open_jot(cx: &mut AppCx, bytes: &[u8], note: &str) -> Activity {
    let snapshot = cx.sys.android_snapshot(JOT).unwrap();
    assert_eq!(snapshot.as_slice(), bytes);
    let package = Package::inspect_snapshot(snapshot).unwrap();
    let values = cx.sys.android_preferences(&package).unwrap();
    let app = package.launch_with(values).unwrap();
    assert_eq!(app.views()[1].text, note);
    app
}

fn save(cx: &mut AppCx, note: &str) -> Activity {
    let mut app = open_jot(cx, V1, "");
    app.replace_text(1, note).unwrap();
    app.click(2).unwrap();
    app.click(2).unwrap();
    assert!(app.needs_save());
    cx.sys.android_save(&mut app).unwrap();
    app
}

fn prompt(cx: &mut AppCx) -> Android {
    let mut app = review(cx, OWNER);
    app.event(cx, Event::Confirm);
    assert!(app.visibility.is_some());
    app
}

fn catalog(cx: &mut AppCx, expected: Option<&str>) {
    let mut app = prompt(cx);
    approve(&mut app, cx, expected.is_some());
    assert_eq!(id(&app), "dev.orbita.catalog");
    cx.ui.now += 1.;
    app.event(cx, Event::Click(4));
    if let Some(detail) = expected {
        assert_eq!(id(&app), "dev.orbita.jot");
        let Page::Running { activity, .. } = &app.page else {
            unreachable!()
        };
        assert_eq!(activity.views()[3].text, detail);
    } else {
        assert_eq!(id(&app), "dev.orbita.catalog");
    }
}

#[test]
fn jot_update_preserves_each_users_note_and_catalog_requires_fresh_consent() {
    let mut sys = ShellPort::demo("VM", "CPU");
    // Sharing immutable buffers is legal. The homes still own distinct files.
    let jot = Package::inspect(V1.to_vec()).unwrap();
    let reader = Package::inspect(PACKAGE.to_vec()).unwrap();
    let install = |cx: &mut AppCx| {
        assert!(cx.sys.android_catalog().unwrap().is_empty());
        cx.sys.android_apply(Operation::Install, &jot).unwrap();
        cx.sys.android_apply(Operation::Install, &reader).unwrap();
    };
    let (mut old, mut removal, mut update, mut consent) = signed_in(&mut sys, 0, |cx| {
        install(cx);
        let mut old = save(cx, "Первый");
        old.replace_text(1, "late").unwrap();
        old.click(2).unwrap();
        old.click(2).unwrap();
        catalog(cx, Some("Version 1.0 · Build 1"));
        cx.sys.write_file(UPDATE, V2).unwrap();
        (
            old,
            review(cx, "android-remove:dev.orbita.jot"),
            review(cx, UPDATE),
            prompt(cx),
        )
    });

    signed_in(&mut sys, 1, |cx| {
        install(cx);
        save(cx, "Second");
        assert_eq!(cx.sys.android_save(&mut old), Err(Error::Changed));
        assert_eq!(update.confirm(cx), Err(Error::Changed));
        assert_eq!(removal.confirm(cx), Err(Error::Changed));
        open_jot(cx, V1, "Second");
        catalog(cx, None);
    });

    signed_in(&mut sys, 0, |cx| {
        // Same file and window number after a new login. The previous
        // approval sheet and the reviewed update must both have expired.
        frame(&mut consent, cx, 1., true, false);
        assert!(matches!(consent.page, Page::Failed(Error::Changed)));
        assert_eq!(update.confirm(cx), Err(Error::Changed));
        assert_eq!(cx.sys.android_save(&mut old), Err(Error::Changed));
        open_jot(cx, V1, "Первый");
        let mut fresh = review(cx, UPDATE);
        fresh.event(cx, Event::Confirm);
        open_jot(cx, V2, "Первый");
        cx.ui.now += 1.;
        fresh.event(cx, Event::Confirm);
        assert!(
            matches!(&fresh.page, Page::Running { activity, .. } if activity.views()[1].text == "Первый")
        );
        catalog(cx, Some("Version 2.0 · Build 2"));
    });

    signed_in(&mut sys, 1, |cx| {
        assert!(cx.sys.read_file(UPDATE).is_err());
        open_jot(cx, V1, "Second");
        catalog(cx, None);
        catalog(cx, Some("Version 1.0 · Build 1"));
    });
}

#[test]
fn reinstalling_identical_jot_bytes_invalidates_pending_launch_and_removal() {
    let mut sys = ShellPort::demo("VM", "CPU");
    signed_in(&mut sys, 0, |cx| {
        let jot = Package::inspect(V1.to_vec()).unwrap();
        cx.sys.android_apply(Operation::Install, &jot).unwrap();
        let mut launch = review(cx, JOT);
        let mut remove = review(cx, "android-remove:dev.orbita.jot");
        cx.sys.android_apply(Operation::Remove, &jot).unwrap();
        cx.sys.android_apply(Operation::Install, &jot).unwrap();
        save(cx, "New data");
        assert_eq!(launch.confirm(cx), Err(Error::Changed));
        assert_eq!(remove.confirm(cx), Err(Error::Changed));
        open_jot(cx, V1, "New data");
    });
}
