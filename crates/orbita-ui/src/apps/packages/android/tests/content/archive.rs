use super::*;

const ARCHIVE: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/archive/Archive.apk");
const COURIER: &[u8] = include_bytes!("../../../../../../../orbita-apk/tests/courier/Courier.apk");
const COURIER_OWNER: &str = "/home/user/Android/dev.orbita.courier.apk";
const PLAYER: &str = "/home/user/Загрузки/ZZ.apk";
const OWNER: &str = "/home/user/Android/dev.orbita.archive.apk";

fn select(cx: &mut AppCx) -> Packages {
    select_with(cx, ARCHIVE)
}

fn select_with(cx: &mut AppCx, apk: &[u8]) -> Packages {
    cx.sys.write_file(PLAYER, apk).unwrap();
    let mut p = Packages::new(Some(PLAYER), cx.sys);
    let app = &mut p.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    app.event(cx, Event::Click(2));
    assert_eq!(
        running(app).media_request().unwrap().mime(),
        orbita_apk::APK_MIME
    );
    for _ in 0..5 {
        frame(app, cx, false);
    }
    frame(app, cx, true);
    frame(app, cx, false);
    assert!(app.picker.is_none() && app.offer.is_some());
    frame(app, cx, false);
    app.resolve_drop(cx, true);
    assert!(app.offer.is_some());
    cx.ui.now += 1.;
    p
}

fn review(app: &mut Android, cx: &mut AppCx) {
    app.resolve_drop(cx, true);
    assert_eq!(running(app).views()[0].text, ID);
    assert_eq!(running(app).views()[1].text, "1.0");
    assert!(running(app).retains_archive());
    assert!(app.archive.is_some());
    cx.ui.now += 1.;
    app.event(cx, Event::Click(3));
    assert!(
        matches!(&app.page,Page::Review{package,source, installed:false,deleting:false,..} if package.info().id==ID && source==SOURCE)
    );
    app.event(cx, Event::Confirm);
    assert!(cx.sys.read_file(&installed_path(ID).unwrap()).is_err());
    cx.ui.now += 1.;
}

#[test]
fn apk_is_uploaded_to_its_trusted_review_only_then_installed_without_running() {
    let mut d = setup();
    d.enable_phone();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut p = select(&mut cx);
    review(&mut p.android, &mut cx);
    p.android.event(&mut cx, Event::Confirm);
    assert_eq!(
        cx.sys.read_file(&installed_path(ID).unwrap()).unwrap(),
        COUNTER
    );
    assert!(p.android.archive.is_none());
    p.android.event(&mut cx, Event::Confirm);
    assert!(matches!(
        &p.android.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
}

#[test]
fn picker_cancellation_truncation_and_source_change_return_no_capability() {
    for mode in 0..4 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        if mode == 1 {
            cx.sys
                .write_file(SOURCE, &COUNTER[..COUNTER.len() - 1])
                .unwrap();
        }
        if mode == 3 {
            cx.sys.write_file(SOURCE, PNG).unwrap();
        }
        let mut p = select(&mut cx);
        if mode == 2 {
            cx.sys.write_file(SOURCE, COUNTER).unwrap();
        }
        p.android.resolve_drop(&mut cx, mode != 0);
        assert!(p.android.archive.is_none());
        assert!(!running(&p.android).retains_archive());
        assert_eq!(running(&p.android).views()[0].text, "Выбор отменён");
        cx.ui.now += 1.;
        p.android.event(&mut cx, Event::Click(3));
        assert!(matches!(p.android.page, Page::Running { .. }));
        assert!(cx.sys.read_file(&installed_path(ID).unwrap()).is_err());
    }
}

#[test]
fn replacing_either_apk_focusing_out_locking_or_cancelling_discards_the_review() {
    for mode in 0..5 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut p = select(&mut cx);
        review(&mut p.android, &mut cx);
        match mode {
            0 => cx.sys.write_file(SOURCE, COUNTER).unwrap(),
            1 => cx.sys.write_file(OWNER, ARCHIVE).unwrap(),
            2 => {
                cx.focused = false;
                frame(&mut p.android, &mut cx, false);
                cx.focused = true;
            }
            3 => p.revoke_drop(),
            _ => p.android.event(&mut cx, Event::Back),
        }
        p.android.event(&mut cx, Event::Confirm);
        assert!(p.android.archive.is_none());
        assert!(cx.sys.read_file(&installed_path(ID).unwrap()).is_err());
    }
}

#[test]
fn only_one_literal_download_is_eligible_even_if_a_file_is_renamed() {
    assert!(super::super::super::content::download(SOURCE));
    assert!(super::super::super::content::download(
        "/home/user/Downloads/app.APK"
    ));
    for path in [
        "/home/user/Downloads/nested/app.apk",
        "/home/user/Downloads/.app.apk",
        "/home/user/Downloads/app.apk.part",
        "/home/user/Downloads/../Downloads/app.apk",
        "/home/user/Downloads/a\u{202e}x.apk",
        "/home/user/Downloads/app.png",
        "/home/user/Android/dev.orbita.counter.apk",
        "/home/user/plain.apk",
    ] {
        assert!(!super::super::super::content::download(path), "{path}");
    }
    assert!(!Packages::can_offer_path(SOURCE));
}

#[test]
fn session_commit_requires_the_system_review_of_the_original_file() {
    let path = installed_path(ID).unwrap();
    for mode in 0..7 {
        let mut d = setup();
        d.enable_phone();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut p = select_with(&mut cx, COURIER);
        let app = &mut p.android;
        app.resolve_drop(&mut cx, true);
        assert!(running(app).retains_archive());
        assert!(app.archive.is_some());
        assert_eq!(running(app).views()[0].text, ID);
        assert!(cx.sys.read_file(&path).is_err());
        cx.ui.now += 1.;
        match mode {
            1 => cx.sys.write_file(SOURCE, COUNTER).unwrap(),
            2 => cx.sys.write_file(COURIER_OWNER, COURIER).unwrap(),
            3 => {
                cx.focused = false;
                frame(app, &mut cx, false);
                cx.focused = true;
            }
            4 => {
                app.event(&mut cx, Event::Click(4));
                frame(app, &mut cx, false);
                assert!(!running(app).retains_archive());
                cx.ui.now += 1.;
            }
            _ => {}
        }
        app.event(&mut cx, Event::Click(3));
        assert!(cx.sys.read_file(&path).is_err());
        if (1..=4).contains(&mode) {
            assert!(app.archive.is_none(), "{mode}");
            assert!(!matches!(app.page, Page::Review { .. }), "{mode}");
            continue;
        }
        assert!(matches!(
            &app.page,
            Page::Review { package, source, installed: false, .. }
                if package.info().id == ID && source == SOURCE
        ));
        app.event(&mut cx, Event::Confirm);
        assert!(cx.sys.read_file(&path).is_err());
        cx.ui.now += 1.;
        match mode {
            5 => cx.sys.write_file(SOURCE, COUNTER).unwrap(),
            6 => cx.sys.write_file(COURIER_OWNER, COURIER).unwrap(),
            _ => {}
        }
        app.event(&mut cx, Event::Confirm);
        assert!(app.archive.is_none());
        if mode == 0 {
            assert_eq!(cx.sys.read_file(&path).unwrap(), COUNTER);
            assert!(matches!(
                app.page,
                Page::Review {
                    installed: true,
                    ..
                }
            ));
        } else {
            assert!(cx.sys.read_file(&path).is_err(), "{mode}");
        }
    }
}
