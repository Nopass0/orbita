use super::*;
use crate::{FrameInput, apps::App, shell::Desktop, system::DemoSystem};

const COUNTER: &[u8] = include_bytes!("../../../../../orbita-apk/tests/counter/Counter.apk");
const SOURCE: &str = "/home/user/Загрузки/Counter.apk";
const ID: &str = "dev.orbita.counter";

fn setup() -> Desktop {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.sys.write_file(SOURCE, COUNTER).unwrap();
    d
}
fn context<'a>(d: &'a mut Desktop, requests: &'a mut Vec<Request>) -> AppCx<'a> {
    AppCx {
        ui: &mut d.ui,
        sys: d.sys.as_mut(),
        settings: &mut d.settings,
        stats: &d.stats,
        requests,
        focused: true,
        wid: 55,
    }
}

#[test]
fn android_install_never_runs_and_double_click_does_not_accept_next_action() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(SOURCE, cx.sys));
    app.poll(&mut cx);
    assert!(matches!(
        app.page,
        Page::Review {
            installed: false,
            ..
        }
    ));
    assert!(cx.sys.android_catalog().unwrap().is_empty());
    cx.sys.write_file(SOURCE, b"source changed").unwrap();
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(
        app.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
    assert_eq!(
        cx.sys.read_file(&installed_path(ID).unwrap()).unwrap(),
        COUNTER
    );
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(
        app.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(app.page, Page::Running { .. }));
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Click(2));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[1].text, "27");
    app.event(&mut cx, Event::Back);
    assert!(matches!(app.page, Page::Catalog(_)));
    let path = installed_path(ID).unwrap();
    app.event(&mut cx, Event::Select(path.clone()));
    app.poll(&mut cx);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Remove);
    app.event(&mut cx, Event::Confirm);
    assert!(cx.sys.read_file(&path).is_ok());
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(cx.sys.read_file(&path).is_err());
    assert_eq!(cx.sys.read_file(SOURCE).unwrap(), b"source changed");
}

#[test]
fn android_command_only_reaches_review_and_cannot_launch_a_replaced_copy() {
    let mut d = setup();
    d.enable_phone();
    let command = format!("android install {SOURCE}");
    assert_eq!(d.sys.exec(&command).status, 0);
    for time in [0.1, 0.3, 0.8, 1.5, 2.0] {
        let f = FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time,
            ..Default::default()
        };
        let _ = d.frame(&f);
    }
    assert!(d.windows.iter().any(|w|matches!(&w.app,App::Packages(app) if matches!(app.android.page,Page::Review{installed:false,..}))));
    assert!(d.sys.android_catalog().unwrap().is_empty());
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(SOURCE, cx.sys));
    app.poll(&mut cx);
    cx.ui.now += 1.;
    app.confirm(&mut cx).unwrap();
    cx.sys
        .write_file(&installed_path(ID).unwrap(), b"new version")
        .unwrap();
    assert_eq!(app.confirm(&mut cx), Err(Error::Changed));
    assert!(matches!(
        app.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
    assert_eq!(AppKind::document("counter.APK"), AppKind::Packages);
}

#[test]
fn android_reuses_one_review_for_repeated_requests_without_replacing_live_activities() {
    let mut d = setup();
    let first = d.open(AppKind::Packages, Some(SOURCE));
    for _ in 0..36 {
        assert_eq!(d.open(AppKind::Packages, Some(SOURCE)), first);
    }
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(SOURCE, cx.sys));
    app.poll(&mut cx);
    let review = app.sequence;
    assert!(app.replace_review(SOURCE, cx.sys));
    app.poll(&mut cx);
    assert_ne!(review, app.sequence);
    cx.ui.now += 1.;
    app.confirm(&mut cx).unwrap();
    cx.ui.now += 1.;
    app.confirm(&mut cx).unwrap();
    assert!(!app.replace_review(SOURCE, cx.sys));
    assert!(matches!(app.page, Page::Running { .. }));
}
