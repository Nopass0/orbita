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

#[test]
fn compat_review_runs_only_an_explicitly_confirmed_immutable_snapshot() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let source = "/home/user/Загрузки/hello.exe";
    let exe = include_bytes!("../../../../../orbita-compat/tests/examples/hello.exe");
    let elf = include_bytes!("../../../../../orbita-compat/tests/examples/hello.elf");
    cx.sys.write_file(source, exe).unwrap();
    let mut app = Android::default();
    app.event(&mut cx, Event::PcList);
    assert!(matches!(&app.page,Page::PcList(entries) if entries.iter().any(|e|e.path==source)));
    app.event(&mut cx, Event::Select(String::from(source)));
    app.poll(&mut cx);
    app.event(&mut cx, Event::RunConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
    cx.sys.write_file(source, elf).unwrap();
    cx.ui.now += 1.;
    app.event(&mut cx, Event::RunConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Running(_))));
    assert!(!app.replace_review(source, cx.sys));
    app.poll(&mut cx);
    assert!(
        matches!(&app.page,Page::Console(compat::Panel::Done(out)) if out.output.code==27 && out.output.stdout=="Hello from Windows\r\n")
    );
    assert!(cx.ui.clipboard.text().is_empty());
    cx.ui.now += 1.;
    app.event(&mut cx, Event::CopyConsole);
    assert_eq!(cx.ui.clipboard.text(), "Hello from Windows\r\n");
    assert!(app.replace_review(source, cx.sys));
    app.poll(&mut cx);
    assert!(
        matches!(&app.page,Page::Console(compat::Panel::Review(compat::Reviewed::Binary{info,..})) if info.platform==orbita_compat::Platform::Linux)
    );
    app.event(&mut cx, Event::Back);
    assert!(matches!(app.page, Page::PcList(_)));
}

#[test]
fn compat_open_is_only_a_review_and_reuses_the_same_pending_window() {
    let mut d = setup();
    d.enable_phone();
    let source = "/home/user/hello";
    d.sys
        .write_file(
            source,
            include_bytes!("../../../../../orbita-compat/tests/examples/hello.elf"),
        )
        .unwrap();
    assert_eq!(d.sys.exec("compat open /home/user/hello").status, 0);
    for time in [0.1, 0.3, 0.8, 1.5, 2.0] {
        let _ = d.frame(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time,
            ..Default::default()
        });
    }
    assert!(d.windows.iter().any(|w|matches!(&w.app,App::Packages(app) if matches!(app.android.page,Page::Console(compat::Panel::Review(_))))));
    let n = d.windows.len();
    let arg = "compat:/home/user/hello";
    for _ in 0..18 {
        d.open(AppKind::Packages, Some(arg));
    }
    assert_eq!(n, d.windows.len());
}

#[test]
fn java_documents_are_reviewed_before_launching_the_original_snapshot() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    for (source, bytes, title, expected) in [
        (
            "/home/user/Order 'a'.Jar",
            &include_bytes!("../../../../../orbita-jvm/tests/examples/order.jar")[..],
            "checkout.Order",
            "Items 3 = 447\n",
        ),
        (
            "/home/user/Загрузки/Sum.CLASS",
            &include_bytes!("../../../../../orbita-jvm/tests/examples/Sum.class")[..],
            "Sum",
            "Sum = 31\n",
        ),
    ] {
        assert_eq!(AppKind::document(source), AppKind::Packages);
        cx.sys.write_file(source, bytes).unwrap();
        let mut app = Android::default();
        app.event(&mut cx, Event::PcList);
        assert!(matches!(&app.page,Page::PcList(entries) if entries.iter().any(|e|e.path==source)));
        assert!(app.route(source, cx.sys));
        app.poll(&mut cx);
        assert!(matches!(
            app.page,
            Page::Console(compat::Panel::Checking(_))
        ));
        cx.sys.write_file(source, b"source changed").unwrap();
        app.poll(&mut cx);
        app.event(&mut cx, Event::RunConsole);
        assert!(
            matches!(&app.page,Page::Console(compat::Panel::Review(compat::Reviewed::Java{info,..})) if info.main_class==title)
        );
        cx.ui.now += 1.;
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(compat::Panel::Running(_))));
        assert!(!app.replace_review(source, cx.sys));
        app.poll(&mut cx);
        assert!(
            matches!(&app.page,Page::Console(compat::Panel::Done(out)) if out.output.stdout==expected && out.output.code==0)
        );
        assert!(cx.ui.clipboard.text().is_empty());
        assert!(app.replace_review(source, cx.sys));
        app.poll(&mut cx);
        app.poll(&mut cx);
        assert!(matches!(&app.page, Page::Console(compat::Panel::Failed(_))));
    }
}

#[test]
fn compat_other_package_formats_never_enter_the_native_or_console_loader() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    for file in ["x.rpm", "y.AppImage", "z.DEB", "test.MSI"] {
        let mut app = Android::default();
        let path = format!("/home/user/{file}");
        assert_eq!(AppKind::document(file), AppKind::Packages);
        cx.sys
            .write_file(
                &path,
                include_bytes!("../../../../../orbita-compat/tests/examples/hello.exe"),
            )
            .unwrap();
        assert!(app.route(&path, cx.sys));
        app.poll(&mut cx);
        cx.ui.now += 1.;
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(compat::Panel::Failed(_))));
    }
}

#[test]
fn android_xml_install_finds_buttons_by_id_and_keeps_dex_off_the_review_page() {
    let mut desktop = setup();
    desktop.enable_phone();
    let apk = include_bytes!("../../../../../orbita-apk/tests/calculator/Integer.apk");
    let file = "/home/user/Integer.apk";
    desktop.sys.write_file(file, apk).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    let mut app = Android::default();
    assert!(app.route(file, cx.sys));
    app.poll(&mut cx);
    assert!(matches!(
        app.page,
        Page::Review {
            installed: false,
            ..
        }
    ));
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(
        app.page,
        Page::Review {
            installed: true,
            ..
        }
    ));
    assert_eq!(cx.sys.android_catalog().unwrap(), ["dev.orbita.calculator"]);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    // A held tap from Open must not leak into the new activity.
    app.event(&mut cx, Event::Click(6));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[1].text, "0");
    cx.ui.now = app.armed_at + 0.01;
    for key in ["6", "×", "7", "="] {
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        assert_eq!(activity.title(), "Integer");
        let index = activity
            .views()
            .iter()
            .position(|view| view.text == key && view.interactive)
            .unwrap();
        cx.ui.now += 0.1;
        app.event(&mut cx, Event::Click(index));
    }
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[1].text, "42");
}
