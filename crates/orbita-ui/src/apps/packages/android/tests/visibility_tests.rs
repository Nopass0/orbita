use super::*;
use crate::input::MouseButtons;

mod profiles;

const PACKAGE: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/catalog/Catalog.apk");
const CATALOG: &str = "/home/user/Загрузки/Catalog.apk";
const OWNER: &str = "/home/user/Android/dev.orbita.catalog.apk";

fn prepare(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(CATALOG, PACKAGE).unwrap();
    let other = Package::inspect(COUNTER.to_vec()).unwrap();
    cx.sys.android_apply(Operation::Install, &other).unwrap();
    let mut p = Packages::new(Some(CATALOG), cx.sys);
    p.android.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        p.android.event(cx, Event::Confirm);
    }
    assert!(matches!(
        p.android.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
    assert!(p.android.visibility.is_some());
    p
}

fn frame(app: &mut Android, cx: &mut AppCx, time: f64, allow: bool, down: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + time,
        scale: 1.,
        mouse: Some(Vec2::new(if allow { 348. } else { 126. }, 558.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn approve(a: &mut Android, cx: &mut AppCx, allow: bool) {
    for down in [false, true, false] {
        frame(a, cx, 0.65, allow, down);
    }
    for _ in 0..5 {
        frame(a, cx, 0.26, allow, false);
    }
}

fn id(a: &Android) -> &str {
    let Page::Running { activity, .. } = &a.page else {
        panic!("catalog failed to run")
    };
    activity.views()[2].text.as_str()
}

#[test]
fn package_list_consent_rejects_held_taps_and_uses_only_the_current_profile() {
    for allow in [false, true] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut p = prepare(&mut cx);
        let a = &mut p.android;
        frame(a, &mut cx, 0.05, true, true);
        frame(a, &mut cx, 0.8, true, false);
        assert!(a.visibility.is_some());
        approve(a, &mut cx, allow);
        assert!(a.visibility.is_none());
        assert_eq!(id(a), "dev.orbita.catalog");
        cx.ui.now += 1.;
        a.event(&mut cx, Event::Click(4));
        assert_eq!(id(a), if allow { ID } else { "dev.orbita.catalog" });
    }
}

#[test]
fn package_list_consent_dies_on_replacement_lock_or_focus_loss() {
    for change in 0..3 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut p = prepare(&mut cx);
        match change {
            0 => {
                cx.focused = false;
                frame(&mut p.android, &mut cx, 1., true, false);
            }
            1 => p.revoke_drop(),
            _ => {
                cx.sys.write_file(OWNER, b"changed").unwrap();
                frame(&mut p.android, &mut cx, 1., true, false);
                assert!(matches!(p.android.page, Page::Failed(Error::Changed)));
            }
        }
        assert!(p.android.visibility.is_none());
        assert!(!matches!(p.android.page, Page::Running { .. }));
    }
}

#[test]
fn documents_require_a_fresh_explicit_tap_on_the_bound_profile() {
    const FOLDERS: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/folders/Folders.apk");
    const PATH: &str = "/home/user/Android/dev.orbita.folders.apk";
    for case in 0..5 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        cx.sys.write_file(CATALOG, FOLDERS).unwrap();
        let mut p = Packages::new(Some(CATALOG), cx.sys);
        p.android.poll(&mut cx);
        for _ in 0..2 {
            cx.ui.now += 1.;
            p.android.event(&mut cx, Event::Confirm);
        }
        assert!(p.android.visibility.is_some());
        assert!(matches!(p.android.page, Page::Catalog(_)));
        assert!(p.android.receiver.is_none());
        frame(&mut p.android, &mut cx, 0.05, true, true);
        frame(&mut p.android, &mut cx, 0.8, true, false);
        assert!(p.android.visibility.is_some());
        match case {
            0 => approve(&mut p.android, &mut cx, true),
            1 => approve(&mut p.android, &mut cx, false),
            2 => {
                cx.focused = false;
                frame(&mut p.android, &mut cx, 0.9, true, false);
            }
            3 => p.revoke_drop(),
            _ => {
                cx.sys.write_file(PATH, b"changed").unwrap();
                frame(&mut p.android, &mut cx, 0.9, true, false);
                assert!(matches!(p.android.page, Page::Failed(Error::Changed)));
            }
        }
        assert!(p.android.visibility.is_none());
        let mut opened = requests.iter().filter_map(|request| match request {
            Request::Open(kind, path) => Some((*kind, path.as_deref())),
            _ => None,
        });
        if case == 0 {
            assert!(matches!(
                opened.next(),
                Some((AppKind::Files, Some("/home/user")))
            ));
        }
        assert!(opened.next().is_none());
    }
}
