use super::*;
mod console_input;
mod content;
mod download;
mod notices;
mod drops;
mod haptics;
mod sensors;
mod keys;
mod links;
mod phone;
mod portable;
mod power;
mod shareout;
#[cfg(all(feature = "stream-launch", unix))]
mod stream_actions;
mod visibility_tests;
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
fn android_review_describes_the_manifest_entry_even_in_preview_mode() {
    for (apk, expected) in [
        (COUNTER, ("Activity", "CounterActivity")),
        (
            include_bytes!("../../../../../orbita-apk/tests/echo/Echo.apk").as_slice(),
            ("SEND · text/plain", "EchoActivity"),
        ),
        (
            include_bytes!("../../../../../orbita-apk/tests/relay/Relay.apk").as_slice(),
            ("MAIN + SEND", "NoteActivity"),
        ),
    ] {
        let info = orbita_apk::Info::metadata(apk).unwrap();
        assert_eq!(view::activity_fact(&info), expected);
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
fn android_update_waits_for_both_signed_snapshots_and_an_explicit_tap() {
    const V1: &[u8] = include_bytes!("../../../../../orbita-apk/tests/jot/Jot-v1.apk");
    const V2: &[u8] = include_bytes!("../../../../../orbita-apk/tests/jot/Jot-v2.apk");
    const OTHER: &[u8] = include_bytes!("../../../../../orbita-apk/tests/jot/Jot.apk");
    let mut d = setup();
    d.enable_phone();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    let dest = installed_path("dev.orbita.jot").unwrap();
    cx.sys.write_file(SOURCE, V1).unwrap();
    app.select(String::from(SOURCE), false);
    app.poll(&mut cx);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert_eq!(cx.sys.read_file(&dest).unwrap(), V1);

    for (bytes, failure) in [(OTHER, Error::SignerChanged), (V1, Error::VersionNotNewer)] {
        cx.sys.write_file(SOURCE, bytes).unwrap();
        app.select(String::from(SOURCE), false);
        app.poll(&mut cx);
        assert!(matches!(app.page, Page::Loading(_)));
        app.poll(&mut cx);
        assert!(matches!(app.page, Page::Failed(e) if e == failure));
        assert_eq!(cx.sys.read_file(&dest).unwrap(), V1);
    }
    cx.sys.write_file(SOURCE, V2).unwrap();
    for confirm in [false, true] {
        app.select(String::from(SOURCE), false);
        app.poll(&mut cx);
        app.poll(&mut cx);
        assert!(
            matches!(&app.page, Page::Review{package, installed: false, ..}
            if package.update_from() == Some(1))
        );
        app.event(&mut cx, Event::Confirm); // Stale tap from the previous card.
        assert_eq!(cx.sys.read_file(&dest).unwrap(), V1);
        cx.ui.now += 1.;
        if !confirm {
            app.event(&mut cx, Event::Back);
            assert_eq!(cx.sys.read_file(&dest).unwrap(), V1);
            continue;
        }
        app.event(&mut cx, Event::Confirm);
        app.event(&mut cx, Event::Confirm); // Never launch via double-tap.
        assert_eq!(cx.sys.read_file(&dest).unwrap(), V2);
        assert!(
            matches!(&app.page, Page::Review{package, installed: true, ..}
            if package.update_from().is_none())
        );
    }
}

#[test]
fn android_changed_signed_bytes_keep_the_review_read_only() {
    let mut changed = COUNTER.to_vec();
    changed[10] ^= 1;
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    cx.sys.write_file(SOURCE, &changed).unwrap();
    app.select(String::from(SOURCE), false);
    app.poll(&mut cx);
    cx.ui.now += 1.;
    assert_eq!(app.confirm(&mut cx), Err(Error::SignerInvalid));
    assert!(cx.sys.android_catalog().unwrap().is_empty());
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

fn check_platform(app: &Android, expected: &str) {
    let Page::Console(panel) = &app.page else {
        panic!("expected a program panel");
    };
    assert_eq!(panel.badge(), expected);
}

#[test]
fn compat_review_runs_only_an_explicitly_confirmed_immutable_snapshot() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let source = "/home/user/Загрузки/hello.exe";
    let exe = include_bytes!("../../../../../orbita-compat/tests/examples/hello.exe");
    let linux = include_bytes!("../../../../../../assets/test-kit/hello.orbimg");
    cx.sys.write_file(source, exe).unwrap();
    let mut app = Android::default();
    app.event(&mut cx, Event::PcList);
    assert!(matches!(&app.page,Page::PcList(entries) if entries.iter().any(|e|e.path==source)));
    app.event(&mut cx, Event::Select(String::from(source)));
    app.poll(&mut cx);
    app.event(&mut cx, Event::RunConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
    cx.sys.write_file(source, linux).unwrap();
    cx.ui.now += 1.;
    app.event(&mut cx, Event::RunConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Running(_))));
    check_platform(&app, "Windows");
    assert!(!app.replace_review(source, cx.sys));
    app.poll(&mut cx);
    assert!(
        matches!(&app.page,Page::Console(compat::Panel::Done(out)) if out.output.code==27 && out.output.stdout=="Hello from Windows\r\n")
    );
    assert!(cx.ui.clipboard.text().is_empty());
    check_platform(&app, "Windows");
    cx.ui.now += 1.;
    app.event(&mut cx, Event::CopyConsole);
    assert_eq!(cx.ui.clipboard.text(), "Hello from Windows\r\n");
    assert!(app.replace_review(source, cx.sys));
    app.poll(&mut cx);
    assert!(
        matches!(&app.page,Page::Console(compat::Panel::Review(compat::Reviewed::Binary{info,..})) if info.platform==orbita_compat::Platform::Linux)
    );
    check_platform(&app, "Linux");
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
            include_bytes!("../../../../../../assets/test-kit/hello.orbimg"),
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
        check_platform(&app, "JVM");
        assert!(!app.replace_review(source, cx.sys));
        app.poll(&mut cx);
        assert!(
            matches!(&app.page,Page::Console(compat::Panel::Done(out)) if out.output.stdout==expected && out.output.code==0)
        );
        assert!(cx.ui.clipboard.text().is_empty());
        check_platform(&app, "JVM");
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

#[test]
fn compat_literal_fields_rerun_the_snapshot_only_after_fresh_confirmation() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    for (source, data, args, expected) in [
        (
            "/home/user/order.jar",
            &include_bytes!("../../../../../orbita-jvm/tests/examples/order.jar")[..],
            "7",
            "Items 7 = 1043\n",
        ),
        (
            "/home/user/demo.orbimg",
            &include_bytes!("../../../../../../assets/test-kit/hello.orbimg")[..],
            "' words > fake'",
            "Hello from Linux words > fake\n",
        ),
    ] {
        cx.sys.write_file(source, data).unwrap();
        let mut app = Android::default();
        assert!(app.route(source, cx.sys));
        app.poll(&mut cx);
        app.poll(&mut cx);
        cx.ui.now += 1.;
        let set_args = |app: &mut Android, value: &str| {
            let Page::Console(compat::Panel::Review(
                compat::Reviewed::Java { arguments, .. }
                | compat::Reviewed::Binary { arguments, .. },
            )) = &mut app.page
            else {
                panic!()
            };
            arguments.set(value);
        };
        set_args(&mut app, "\"missing end");
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
        set_args(&mut app, args);
        cx.sys.write_file(source, b"changed").unwrap();
        app.event(&mut cx, Event::RunConsole);
        app.poll(&mut cx);
        let Page::Console(compat::Panel::Done(done)) = &app.page else {
            panic!()
        };
        assert_eq!(done.output.stdout, expected);
        assert!(cx.sys.read_file("/home/user/fake").is_err());
        app.event(&mut cx, Event::EditConsole);
        assert!(matches!(app.page, Page::Console(compat::Panel::Done(_))));
        cx.ui.now += 1.;
        app.event(&mut cx, Event::EditConsole);
        set_args(&mut app, "");
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
        cx.ui.now += 1.;
        app.event(&mut cx, Event::RunConsole);
        app.poll(&mut cx);
        let Page::Console(compat::Panel::Done(done)) = &app.page else {
            panic!()
        };
        assert_ne!(done.output.stdout, expected);
    }
}

#[test]
fn android_words_uses_only_its_focused_edit_text_and_counts_after_click() {
    let source = "/home/user/words.apk";
    let bytes = include_bytes!("../../../../../orbita-apk/tests/words/Words.apk");
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    cx.sys.write_file(source, bytes).unwrap();
    let mut app = Android::default();
    assert!(app.route(source, cx.sys));
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
    }
    let Page::Running { activity, .. } = &app.page else {
        panic!("Words did not open")
    };
    let input = activity.views()[1].identity();
    let key = id2(id2(cx.id("android-edit"), app.sequence), input as u64);
    cx.ui.look.animations = false;
    app.event(&mut cx, Event::Input(1, String::from("held")));
    let draw = |cx: &mut AppCx, app: &mut Android, typed: &str| {
        cx.ui.begin(&FrameInput {
            time: cx.ui.now + 1.,
            width: 480,
            height: 1040,
            scale: 1.,
            text: String::from(typed),
            ..Default::default()
        });
        app.ui(cx, Rect::new(0., 50., 480., 936.), false);
    };
    draw(&mut cx, &mut app, "not focused");
    cx.ui.focus = Some(key);
    draw(&mut cx, &mut app, "Привет 👋");
    draw(&mut cx, &mut app, "\u{2067}override");
    draw(&mut cx, &mut app, &"я".repeat(81));
    draw(&mut cx, &mut app, &"я".repeat(300));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[1].text, "Привет 👋");
    assert_eq!(activity.views()[7].text, "0");
    app.event(&mut cx, Event::Click(4));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[7].text, "2");
    assert_eq!(activity.views()[8].text, "8");
    assert_eq!(activity.views()[9].text, "Привет 👋");
    app.event(&mut cx, Event::Click(2));
    app.event(&mut cx, Event::Click(3));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[8].text, "7");
    assert_eq!(activity.views()[9].text, "Текст скрыт");
    app.event(&mut cx, Event::Click(10));
    draw(&mut cx, &mut app, "");
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[1].text, "");
    assert_eq!(activity.views()[7].text, "0");
    assert!(cx.ui.clipboard.text().is_empty());
}

#[test]
fn android_uses_the_restored_language_pack_without_reading_it_from_dex() {
    let source = "/home/user/words.apk";
    let words = include_bytes!("../../../../../orbita-apk/tests/words/Words.apk");
    let mut d = setup();
    d.settings.language = Language::English;
    d.sys.write_file(source, words).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(source, cx.sys));
    app.poll(&mut cx);
    assert!(matches!(&app.page, Page::Review{package,..} if package.info().label == "Word count"));

    let mut record = b"orbita-language-v1\nde-DE\napp.files=Dateien\n".to_vec();
    record.extend_from_slice(&crate::gfx::bitmap::crc32(&record).to_le_bytes());
    cx.sys.mkdir("/home/user/Locales").unwrap();
    cx.sys
        .write_file("/home/user/Locales/.active-v1", &record)
        .unwrap();
    let mut restored = Desktop::new(d.sys);
    restored.settings.language = Language::English;
    let mut cx = context(&mut restored, &mut requests);
    assert_eq!(cx.ui.locale.active_tag(), Some("de-DE"));
    // Changing languages does not change an existing approval dialog.
    assert!(matches!(&app.page, Page::Review{package,..} if package.info().label == "Word count"));
    assert!(app.replace_review(source, cx.sys));
    app.poll(&mut cx);
    assert!(matches!(&app.page, Page::Review{package,..} if package.info().label == "Wortzahl"));
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
    }
    let Page::Running { activity, .. } = &app.page else {
        panic!("Words did not launch after explicit confirmation")
    };
    assert_eq!(activity.views()[0].text, "Wortzähler");
    assert_eq!(activity.views()[4].text, "Zählen");
}

#[test]
fn android_intent_back_and_save_keep_parent_scroll_and_cancel_stale_clicks() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    let file = "/home/user/Jot.apk";
    let bytes = include_bytes!("../../../../../orbita-apk/tests/jot/Jot.apk");
    cx.sys.write_file(file, bytes).unwrap();
    assert!(app.route(file, cx.sys));
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    app.scroll = 15.;
    app.event(&mut cx, Event::Input(1, "Запись".into()));
    app.event(&mut cx, Event::Click(2));
    assert_eq!(app.scroll, 0.);
    app.event(&mut cx, Event::Click(2));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.depth(), 2);
    assert_eq!(activity.views()[0].text, "Запись");
    assert!(cx.ui.focus.is_none() && cx.ui.hide_keyboard);
    app.event(&mut cx, Event::Back);
    assert_eq!(app.scroll, 15.);
    let state = "/home/user/Android/.storage/dev.orbita.jot.prs";
    assert!(cx.sys.read_file(state).is_err());
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Click(2));
    }
    assert_eq!(app.scroll, 15.);
    assert!(cx.sys.read_file(state).unwrap().starts_with(b"ORBPREF\x01"));
    app.event(&mut cx, Event::Back);
    assert!(matches!(app.page, Page::Catalog(_)));
}

#[test]
fn metadata_copies_only_the_complete_file_digest_on_a_focused_action() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    let preview = cx.sys.android_preview(SOURCE).unwrap();
    app.set(Page::Metadata {
        preview: Box::new(preview),
        logo: None,
        source: SOURCE.into(),
    });
    cx.ui.now = 4.;
    cx.ui.clipboard.set_text("unchanged").unwrap();
    app.event(&mut cx, Event::CopyHash);
    assert_eq!(cx.ui.clipboard.text(), "unchanged");
    for _ in 0..10 {
        app.poll(&mut cx);
    }
    cx.focused = false;
    app.event(&mut cx, Event::CopyHash);
    assert_eq!(cx.ui.clipboard.text(), "unchanged");
    cx.focused = true;
    app.event(&mut cx, Event::CopyHash);
    assert_eq!(
        cx.ui.clipboard.text(),
        "cf896793d1556ac942e120f8c0eb6ad62950492814e37ebe49b70878fe0d19e3"
    );
    assert!(matches!(app.page, Page::Metadata { .. }));
    assert!(cx.sys.android_catalog().unwrap().is_empty());
}

#[test]
fn android_view_only_manifest_cannot_be_installed_removed_or_run() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    let mut preview = cx.sys.android_preview(SOURCE).unwrap();
    let info = &mut preview.info;
    info.abis.push("arm64-v8a".into());
    info.components
        .push(("Service", "dev.orbita.test.Service".into()));
    app.set(Page::Metadata {
        logo: None,
        preview: Box::new(preview),
        source: SOURCE.into(),
    });
    let area = Rect::new(0., 0., 480., 940.);
    for event in [
        Event::Confirm,
        Event::Remove,
        Event::Click(2),
        Event::Confirm,
    ] {
        cx.ui.begin(&FrameInput {
            time: cx.ui.now + 1.,
            width: 480,
            height: 940,
            scale: 1.,
            ..Default::default()
        });
        app.ui(&mut cx, area, false);
        app.event(&mut cx, event);
        assert!(matches!(app.page, Page::Metadata { .. }));
    }
    assert_eq!(cx.sys.read_file(SOURCE).unwrap(), COUNTER);
    assert!(cx.sys.android_catalog().unwrap().is_empty());
    assert!(cx.requests.is_empty());
}

#[test]
fn android_exported_alias_reuses_a_single_review_icon_and_rechecks_the_selected_snapshot() {
    let mut d = setup();
    let alias = include_bytes!("../../../../../orbita-apk/tests/counter/Counter-alias.apk");
    d.sys.write_file(SOURCE, alias).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    assert!(app.route(SOURCE, cx.sys));
    app.poll(&mut cx);
    let Page::Review {
        package,
        logo: Some(tile),
        source,
        ..
    } = &app.page
    else {
        panic!()
    };
    assert_eq!(package.info().label, "Clicks");
    assert_eq!(
        package.info().launcher_alias.as_deref(),
        Some("dev.orbita.counter.Launcher")
    );
    assert_eq!(source, SOURCE);
    let bitmap = Arc::clone(&tile.1);
    for time in [1., 2., 3.] {
        cx.ui.begin(&FrameInput {
            time,
            width: 480,
            height: 940,
            scale: 1.,
            ..Default::default()
        });
        app.ui(&mut cx, Rect::new(0., 0., 480., 940.), false);
        let Page::Review {
            logo: Some(current),
            ..
        } = &app.page
        else {
            panic!()
        };
        assert!(Arc::ptr_eq(&bitmap, &current.1));
    }
    assert!(cx.sys.android_catalog().unwrap().is_empty());
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    let path = installed_path(ID).unwrap();
    let Page::Review {
        source,
        logo: Some(current),
        installed: true,
        ..
    } = &app.page
    else {
        panic!()
    };
    assert_eq!(source, &path);
    assert!(Arc::ptr_eq(&bitmap, &current.1));
    cx.sys.write_file(&path, COUNTER).unwrap();
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Confirm);
    assert!(matches!(app.page, Page::Failed(Error::Changed)));
}
