//! Real tap routing through the same phone shell and keyboard as QEMU.
use super::*;
use crate::input::MouseButtons;
mod touch;

struct Guest(Desktop);

impl Guest {
    fn open(path: &str, bytes: &[u8]) -> Self {
        let mut d = setup();
        d.enable_phone();
        d.settings.look.animations = false;
        d.sys.write_file(path, bytes).unwrap();
        d.open(AppKind::Packages, Some(path));
        let mut guest = Self(d);
        guest.settle();
        guest
    }

    fn frame(&mut self, mouse: Option<Vec2>, down: bool) {
        let time = self.0.ui.now + 0.2;
        self.0.frame(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time,
            mouse,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
    }

    fn settle(&mut self) {
        for _ in 0..6 {
            self.frame(None, false);
        }
    }

    fn tap(&mut self, x: f32, y: f32) {
        for down in [false, true, false] {
            self.frame(Some(Vec2::new(x, y)), down);
        }
    }

    fn page(&self) -> &Page {
        let app = self.0.windows.iter().find_map(|w| match &w.app {
            App::Packages(p) => Some(&p.android.page),
            _ => None,
        });
        app.unwrap()
    }

    fn views(&self) -> &[orbita_apk::View] {
        match self.page() {
            Page::Running { activity, .. } => activity.views(),
            _ => panic!("not in the Activity"),
        }
    }
}

#[test]
fn android_outgoing_text_phone_requires_selection_then_send_then_copy() {
    let mut d = Guest::open(
        "/home/user/ShareOut.apk",
        include_bytes!("../../../../../../orbita-apk/tests/shareout/ShareOut.apk"),
    );
    let echo = include_bytes!("../../../../../../orbita-apk/tests/echo/Echo.apk");
    let receiver = Package::inspect(echo.to_vec()).unwrap();
    d.0.sys
        .android_apply(Operation::Install, &receiver)
        .unwrap();
    d.0.ui.clipboard.set_text("private").unwrap();
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let sender = d.0.focused;
    let app =
        d.0.windows
            .iter_mut()
            .find_map(|w| match &mut w.app {
                App::Packages(app) => Some(app),
                _ => None,
            })
            .unwrap();
    let Page::Running { activity, .. } = &mut app.android.page else {
        panic!("ShareOut did not start")
    };
    activity.replace_text(0, "hello").unwrap();
    d.tap(240., 530.); // Choose via createChooser.
    d.settle();
    assert_eq!(d.0.focused, sender);
    assert_eq!(d.0.ui.clipboard.text(), "private");
    d.tap(240., 968.); // Select Echo. No delivery yet.
    d.settle();
    assert_ne!(d.0.focused, sender);
    assert!(d.0.windows.iter().any(|w| Some(w.id) == d.0.focused
        && matches!(&w.app, App::Packages(app) if matches!(app.android.page, Page::TextShare(_)))));
    d.tap(340., 944.); // Only send to DEX.
    d.settle();
    assert_eq!(d.0.ui.clipboard.text(), "private");
    d.tap(340., 944.); // Export the private reply explicitly.
    d.settle();
    assert_eq!(d.0.ui.clipboard.text(), "Echo: hello");
}

#[test]
fn android_text_share_runs_only_after_send_and_exports_only_after_copy() {
    let mut d = Guest::open(
        "/home/user/echo.apk",
        include_bytes!("../../../../../../orbita-apk/tests/echo/Echo.apk"),
    );
    d.0.ui.clipboard.set_text("private").unwrap();
    d.tap(340., 944.); // Install.
    d.settle();
    d.tap(340., 944.); // Open the system editor, no DEX yet.
    d.settle();
    assert!(matches!(d.page(), Page::TextShare(_)));
    d.tap(340., 944.); // Empty text cannot start a receiver.
    d.settle();
    assert_eq!(d.0.ui.clipboard.text(), "private");
    d.tap(220., 292.);
    d.settle();
    d.tap(35., 952.); // 123
    d.tap(29., 776.);
    d.tap(76., 776.);
    d.tap(445., 952.); // Enter only dismisses the keyboard.
    d.settle();
    d.tap(340., 944.); // Send to DEX.
    d.settle();
    assert_eq!(d.0.ui.clipboard.text(), "private");
    d.tap(340., 944.); // Explicit export to the system clipboard.
    d.settle();
    assert_eq!(d.0.ui.clipboard.text(), "Echo: 12");
    d.tap(92., 944.);
    d.settle();
    assert!(matches!(d.page(), Page::Catalog(_)));
}

#[test]
fn android_phone_edit_count_switch_and_reset_only_receive_foreground_taps() {
    let mut d = Guest::open(
        "/home/user/words.apk",
        include_bytes!("../../../../../../orbita-apk/tests/words/Words.apk"),
    );
    assert!(matches!(
        d.page(),
        Page::Review {
            installed: false,
            ..
        }
    ));
    d.tap(340., 944.);
    d.settle();
    assert!(matches!(
        d.page(),
        Page::Review {
            installed: true,
            ..
        }
    ));
    d.tap(340., 944.);
    d.settle();
    assert_eq!(d.views()[1].text, "");
    d.tap(240., 386.); // EditText
    d.settle();
    d.tap(35., 952.); // 123
    for (x, y) in [
        (29., 776.),
        (76., 776.),
        (265., 952.),
        (123., 776.),
        (170., 776.),
        (217., 776.),
    ] {
        d.tap(x, y);
    }
    assert_eq!(d.views()[1].text, "12 345");
    d.tap(445., 952.); // Enter
    d.settle();
    assert_eq!(d.views()[7].text, "0");
    d.tap(240., 502.);
    assert_eq!(d.views()[7].text, "2");
    assert_eq!(d.views()[8].text, "6");
    assert_eq!(d.views()[9].text, "12 345");
    d.tap(140., 443.);
    assert!(!d.views()[2].checked);
    assert_eq!(d.views()[8].text, "5");
    d.tap(399., 443.);
    assert!(!d.views()[3].checked);
    assert_eq!(d.views()[9].text, "Текст скрыт");
    d.tap(240., 707.);
    assert!(d.views()[2].checked && d.views()[3].checked);
    assert_eq!(d.views()[1].text, "");
    assert_eq!(d.views()[7].text, "0");
    assert_eq!(d.views()[8].text, "0");
}

#[test]
fn java_phone_keyboard_enter_only_closes_input_before_explicit_rerun() {
    let mut d = Guest::open(
        "/home/user/order.jar",
        include_bytes!("../../../../../../orbita-jvm/tests/examples/order.jar"),
    );
    assert!(matches!(d.page(), Page::Console(compat::Panel::Review(_))));
    d.tap(334., 944.);
    d.settle();
    assert!(
        matches!(d.page(), Page::Console(compat::Panel::Done(out)) if out.output.stdout == "Items 3 = 447\n")
    );
    d.tap(84., 944.);
    d.settle();
    assert!(matches!(d.page(), Page::Console(compat::Panel::Review(_))));
    d.tap(230., 829.);
    d.settle();
    d.tap(35., 952.);
    d.tap(310., 776.);
    d.tap(444., 952.);
    d.settle();
    assert!(matches!(d.page(), Page::Console(compat::Panel::Review(_))));
    d.tap(334., 944.);
    d.settle();
    assert!(
        matches!(d.page(), Page::Console(compat::Panel::Done(out)) if out.output.stdout == "Items 7 = 1043\n")
    );
}

#[test]
fn android_phone_hold_keeps_dex_clipboard_and_message_in_the_foreground() {
    let mut d = Guest::open(
        "/home/user/basket.apk",
        include_bytes!("../../../../../../orbita-apk/tests/basket/Basket.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let note = |g: &Guest| {
        matches!(
            g.page(), Page::Running { editors, .. } if editors.message() == Some("Сумма скопирована")
        )
    };
    d.0.ui.clipboard.set_text("Orbita").unwrap();
    d.tap(240., 338.);
    assert_eq!(d.views()[0].text, "В корзине 1\nСумма 2");
    d.tap(240., 182.);
    d.settle();
    assert!(!note(&d));
    let point = Vec2::new(240., 182.);
    d.frame(Some(point), true);
    for _ in 0..5 {
        d.frame(Some(Vec2::new(256., 182.)), true);
    }
    d.frame(Some(point), false);
    assert!(!note(&d));
    d.0.settings.look.animations = true;
    d.frame(Some(point), true);
    for _ in 0..5 {
        d.frame(Some(point), true);
    }
    d.frame(Some(point), false);
    assert!(note(&d));
    assert_eq!(d.0.ui.clipboard.text(), "Orbita");
    // The message is drawn above Reset. Touching it must not press Reset.
    d.tap(240., 872.);
    assert_eq!(d.views()[0].text, "В корзине 1\nСумма 2");
    d.settle();
    d.settle();
    assert!(!note(&d));
    d.tap(240., 872.);
    assert_eq!(d.views()[0].text, "В корзине 0\nСумма 0");
    assert_eq!(d.0.ui.clipboard.text(), "Orbita");
}

#[test]
fn android_list_keeps_a_header_and_does_not_select_when_scrolling() {
    let mut guest = Guest::open(
        "/home/user/Transit.apk",
        include_bytes!("../../../../../../orbita-apk/tests/transit/Transit.apk"),
    );
    for _ in 0..2 {
        guest.tap(340., 944.);
        guest.settle();
    }
    let first = guest.views()[0].text.clone();
    guest.tap(170., 190.);
    assert!(guest.views()[0].text.ends_with("Marina"));
    for _ in 0..2 {
        for (y, down) in [
            (850., true),
            (620., true),
            (370., true),
            (210., true),
            (210., false),
        ] {
            guest.frame(Some(Vec2::new(170., y)), down);
        }
        guest.settle();
    }
    assert!(guest.views()[0].text.ends_with("Marina"));
    guest.tap(170., 148.);
    assert!(guest.views()[0].text.ends_with("Marina"));
    guest.tap(170., 892.);
    assert!(guest.views()[0].text.ends_with("Lighthouse"));
    assert_ne!(guest.views()[0].text, first);
    assert!(guest.views()[30].checked && !guest.views()[1].checked);
}

#[test]
fn android_phone_intent_taps_preserve_the_draft_and_return_on_save() {
    let mut d = Guest::open(
        "/home/user/Jot.apk",
        include_bytes!("../../../../../../orbita-apk/tests/jot/Jot.apk"),
    );
    let path = "/home/user/Android/.storage/dev.orbita.jot.prs";
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    assert!(d.views()[1].input.is_some());
    d.tap(240., 489.);
    d.settle();
    d.tap(35., 952.);
    for (x, y) in [
        (29., 776.),
        (76., 776.),
        (265., 952.),
        (123., 776.),
        (170., 776.),
        (217., 776.),
    ] {
        d.tap(x, y);
    }
    d.tap(445., 952.);
    d.settle();
    assert_eq!(d.views()[1].text, "12 345");
    for save in [false, true] {
        d.tap(240., 550.);
        d.settle();
        assert_eq!(d.views()[0].text, "12 345");
        assert!(d.views()[1].text.ends_with('6'));
        assert!(d.0.sys.read_file(path).is_err());
        if save {
            d.tap(240., 550.);
        } else {
            d.tap(36., 90.);
        }
        d.settle();
        assert_eq!(d.views()[1].text, "12 345");
        assert!(d.views()[1].input.is_some());
    }
    assert!(d.0.sys.read_file(path).unwrap().ends_with(b"12 345"));
}

#[test]
fn android_phone_spinner_grid_and_typed_suggestion_use_the_visible_row() {
    let mut d = Guest::open(
        "/home/user/places.apk",
        include_bytes!("../../../../../../orbita-apk/tests/picker/Picker.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    assert_eq!(d.views()[0].text, "Sofia");
    d.tap(225., 270.);
    d.settle();
    assert_eq!(d.views().len(), 23);
    d.tap(222., 394.);
    d.settle();
    assert_eq!(d.views()[0].text, "South Park");
    assert_eq!(d.views()[2].text, "South Park");
    d.tap(226., 338.);
    d.settle();
    assert_eq!(d.views()[0].text, "South Pier");
    assert_eq!(d.views()[2].text, "South Park");
    d.tap(195., 212.);
    d.settle();
    let time = d.0.ui.now + 0.2;
    d.0.frame(&FrameInput {
        width: 480,
        height: 1040,
        scale: 1.,
        time,
        text: String::from("pI"),
        ..Default::default()
    });
    d.settle();
    assert_eq!(d.views()[0].text, "pI");
    assert_eq!(d.views()[2].text, "South Pier");
    d.tap(210., 268.);
    d.settle();
    assert_eq!(d.views()[0].text, "South Pier");
    assert_eq!(d.views()[1].text, "South Pier");
    assert_eq!(d.views()[2].text, "South Park");
}

#[test]
fn android_phone_seekbar_drags_update_java_and_release_tracking_without_leaking_taps() {
    let mut d = Guest::open(
        "/home/user/Levels.apk",
        include_bytes!("../../../../../../orbita-apk/tests/levels/Levels.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let title = d.views()[0].text.clone();
    let source = d.views()[4].text.clone();
    assert_eq!(d.views()[2].progress(), Some((24, 100)));
    d.frame(Some(Vec2::new(210., 475.)), true);
    d.frame(Some(Vec2::new(339., 475.)), true);
    d.frame(Some(Vec2::new(365., 475.)), true);
    assert_ne!(d.views()[0].text, title);
    let (v, max) = d.views()[2].progress().unwrap();
    assert_eq!(max, 100);
    assert!((70..=100).contains(&v));
    assert_eq!(d.views()[1].text, alloc::format!("{v}"));
    assert_eq!(d.views()[3].progress(), Some((v, 100)));
    assert_ne!(d.views()[4].text, source);
    d.frame(Some(Vec2::new(365., 475.)), false);
    d.settle();
    assert_eq!(d.views()[0].text, title);
    d.tap(165., 475.);
    d.settle();
    assert!(d.views()[2].progress().unwrap().0 < 30);
}

#[test]
fn android_phone_radio_groups_and_toggle_preserve_only_one_selected_item() {
    let mut d = Guest::open(
        "/home/user/Survey.apk",
        include_bytes!("../../../../../../orbita-apk/tests/survey/Survey.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    assert_eq!(d.views()[1].text, "0");
    assert!(d.views()[2].checked && !d.views()[3].checked);
    d.tap(225., 519.);
    d.settle();
    assert!(!d.views()[2].checked && d.views()[3].checked);
    assert_eq!(d.views()[1].text, "1");
    d.tap(212., 579.);
    d.settle();
    assert!(d.views()[4].checked && !d.views()[5].interactive);
}

fn reader_phone() -> Guest {
    let mut d = Guest::open(
        "/home/user/reader.apk",
        include_bytes!("../../../../../../orbita-apk/tests/reader/Reader.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    assert!(d.0.ui.has_file_recipients());
    d.0.sys.mkdir("/home/user/share").unwrap();
    d.0.sys
        .write_file("/home/user/share/photo.txt", b"local copy")
        .unwrap();
    d.0.open(AppKind::Files, Some("/home/user/share"));
    d.settle();
    d
}

fn pick_phone_file(d: &mut Guest) {
    use crate::input::{Key, KeyEvent};
    let at = Vec2::new(68., 186.);
    for down in [false, true, true, true, true, false] {
        d.frame(Some(at), down);
    }
    let popup =
        d.0.ui
            .popup
            .as_ref()
            .expect("long press must open the file menu");
    let row = popup
        .items
        .iter()
        .position(|item| item.label == "Передать в приложение…" || item.label == "Share with app…")
        .expect("no app share command");
    for step in 0..=row {
        let mut input = FrameInput {
            width: 480,
            height: 1040,
            time: d.0.ui.now + 0.2,
            scale: 1.,
            ..Default::default()
        };
        input.keys.push(KeyEvent {
            key: if step == row { Key::Enter } else { Key::Down },
            down: true,
            mods: Default::default(),
        });
        d.0.frame(&input);
    }
    d.settle();
}

fn reader_status(d: &Guest, offering: bool, body: &str) {
    let app =
        d.0.windows
            .iter()
            .find_map(|w| match &w.app {
                App::Packages(app) => Some(app),
                _ => None,
            })
            .unwrap();
    assert_eq!(app.android.offer.is_some(), offering);
    assert_eq!(d.views()[1].text, body);
}

#[test]
fn android_phone_share_requires_a_second_tap_after_the_system_picker() {
    let mut d = reader_phone();
    let files = d.0.focused.unwrap();
    pick_phone_file(&mut d);
    assert_eq!(d.0.focused, Some(files));
    reader_status(&d, false, "Waiting for one file");
    d.tap(240., 968.);
    d.settle();
    assert_ne!(d.0.focused, Some(files));
    reader_status(&d, true, "Waiting for one file");
    d.tap(350., 628.);
    d.settle();
    reader_status(&d, false, "local copy");
    assert_eq!(
        d.0.sys.read_file("/home/user/share/photo.txt").unwrap(),
        b"local copy"
    );
}

#[test]
fn android_phone_share_cannot_retarget_after_an_edit_or_a_closed_window() {
    let mut d = reader_phone();
    let files = d.0.focused;
    pick_phone_file(&mut d);
    d.0.sys
        .write_file("/home/user/share/photo.txt", b"changed")
        .unwrap();
    d.tap(240., 968.);
    d.settle();
    assert_eq!(files, d.0.focused);
    reader_status(&d, false, "Waiting for one file");
    pick_phone_file(&mut d);
    let app =
        d.0.windows
            .iter()
            .find(|w| matches!(&w.app, App::Packages(_)))
            .unwrap()
            .id;
    d.0.close(app);
    d.frame(None, false);
    assert!(!d.0.ui.has_file_recipients());
    d.tap(240., 968.);
    d.settle();
    assert_eq!(files, d.0.focused);
    assert!(
        d.0.windows
            .iter()
            .all(|w| !matches!(&w.app, App::Packages(_)))
    );
}

#[test]
fn a_phone_tap_only_opens_the_browser_after_review() {
    let mut d = Guest::open("/home/user/Links.apk", super::links::LINKS);
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let review = |d: &Guest| {
        d.0.windows
            .iter()
            .any(|w| matches!(&w.app, App::Packages(p) if p.android.link.is_some()))
    };
    let browsers = |d: &Guest| {
        d.0.windows
            .iter()
            .filter(|w| matches!(&w.app, App::Browser(_)))
            .count()
    };
    assert_eq!(d.views()[3].text, "Hello World Self-Aware · APK");
    d.tap(240., 610.);
    d.settle();
    assert!(review(&d));
    assert_eq!(browsers(&d), 0);
    d.tap(145., 670.);
    d.settle();
    assert!(!review(&d));
    assert_eq!(browsers(&d), 0);
    d.tap(240., 610.);
    d.settle();
    assert!(review(&d));
    d.tap(345., 670.);
    d.settle();
    assert_eq!(browsers(&d), 1);
    assert!(!review(&d));
}

fn interactive_selection() -> (Guest, String) {
    let path = orbita_apk::installed_path("dev.orbita.relay").unwrap();
    let apk = include_bytes!("../../../../../../orbita-apk/tests/relay/Relay.apk");
    let mut d = Guest::open("/home/user/local.apk", apk);
    d.0.ui.clipboard.set_text("private").unwrap();
    d.tap(340., 944.);
    d.settle();
    let stamp = d.0.sys.share_snapshot(&path).unwrap();
    let text = crate::apps::SharedText::new("selected".into()).unwrap();
    let selection = Packages::receive_text(&path, stamp, text, d.0.sys.as_mut()).unwrap();
    let win =
        d.0.windows
            .iter_mut()
            .find(|w| matches!(w.app, App::Packages(_)))
            .unwrap();
    win.app = App::Packages(selection);
    d.settle();
    assert!(matches!(d.page(), Page::TextShare(_)));
    (d, path)
}

#[test]
fn android_interactive_share_delivers_after_consent_and_rolls_back_missing_targets() {
    let (mut d, _) = interactive_selection();
    d.tap(340., 944.);
    d.settle();
    assert_eq!(d.views()[0].text, "Note\nselected");
    d.tap(220., 336.);
    d.settle();
    assert_eq!(d.views()[0].text, "Private\nselected");
    d.tap(220., 785.);
    d.settle();
    assert_eq!(d.views()[0].text, "Private\nselected");
    let Page::Running { editors, .. } = d.page() else {
        panic!()
    };
    assert!(editors.message().is_some());
    assert_eq!(d.0.ui.clipboard.text(), "private");
}

#[test]
fn android_interactive_share_rechecks_after_a_package_change() {
    let (mut d, path) = interactive_selection();
    d.0.sys.write_file(&path, b"changed").unwrap();
    d.tap(340., 944.);
    d.settle();
    assert!(matches!(d.page(), Page::Failed(Error::Changed)));
    assert_eq!(d.0.ui.clipboard.text(), "private");
}

#[test]
fn android_profile_reports_the_selected_shell_without_real_device_ids() {
    let src = "/home/user/profile.apk";
    let apk = include_bytes!("../../../../../../orbita-apk/tests/profile/Profile.apk");
    let mut phone = Guest::open(src, apk);
    for _ in 0..2 {
        phone.tap(340., 944.);
        phone.settle();
    }
    let title = &phone.views()[0].text;
    assert!(title.starts_with("Orbita Phone\nOrbita\nOrbita\norbita_phone\norbita_os_phone\n"));
    assert!(title.ends_with("\n0\nunknown"));

    let mut desktop = setup();
    desktop.sys.write_file(src, apk).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    let mut app = Android::default();
    assert!(app.route(src, cx.sys));
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
    }
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    let title = &activity.views()[0].text;
    assert!(
        title.starts_with("Orbita Desktop\nOrbita\nOrbita\norbita_desktop\norbita_os_desktop\n")
    );
    assert!(title.ends_with("\n0\nunknown"));
}

#[test]
fn android_display_uses_the_activity_surface_scale_and_theme_on_both_shells() {
    let src = "/home/user/viewport.apk";
    let apk = include_bytes!("../../../../../../orbita-apk/tests/viewport/Viewport.apk");
    let mut phone = Guest::open(src, apk);
    for _ in 0..2 {
        phone.tap(340., 944.);
        phone.settle();
    }
    let title = &phone.views()[0].text;
    let mut lines = title.lines();
    let pixels = lines.next().unwrap().strip_suffix(" px").unwrap();
    let dp = lines.next().unwrap().strip_suffix(" dp").unwrap();
    assert_eq!(pixels, dp);
    let (w, h) = dp.split_once(" × ").unwrap();
    assert!((380..=442).contains(&w.parse::<i32>().unwrap()));
    assert!((750..950).contains(&h.parse::<i32>().unwrap()));
    assert!(title.contains("\n160 dpi\n48 dp = 48 px\nPortrait"));
    assert_eq!(title.lines().last(), Some("ru"));

    let mut desktop = setup();
    desktop.sys.write_file(src, apk).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    let mut app = Android::default();
    assert!(app.route(src, cx.sys));
    app.poll(&mut cx);
    cx.ui.p.scale = 1.5;
    cx.ui.theme.mode = crate::tokens::ThemeMode::Dark;
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.sync_display(&cx, Rect::new(0., 0., 330., 480.));
        app.event(&mut cx, Event::Confirm);
    }
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(
        activity.views()[0].text,
        "474 × 657 px\n316 × 438 dp\n240 dpi\n48 dp = 72 px\nPortrait · Dark\nru"
    );
    cx.ui.p.scale = 1.;
    cx.ui.theme.mode = crate::tokens::ThemeMode::Light;
    app.sync_display(&cx, Rect::new(10., 10., 430., 219.));
    let Page::Running { activity, .. } = &mut app.page else {
        panic!()
    };
    activity.click(1).unwrap();
    assert_eq!(
        activity.views()[0].text,
        "416 × 177 px\n416 × 177 dp\n160 dpi\n48 dp = 48 px\nLandscape · Light\nru"
    );
}

#[test]
fn android_rotation_replaces_only_the_stable_foreground_window() {
    let src = "/home/user/Rotation.apk";
    let mut desktop = setup();
    desktop.sys.write_file(
        src,
        include_bytes!("../../../../../../orbita-apk/tests/rotation/Rotation.apk"),
    ).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    let mut packages = Packages::default();
    assert!(packages.android.route(src, cx.sys));
    packages.android.poll(&mut cx);
    cx.ui.p.scale = 1.;
    for _ in 0..2 {
        assert_eq!(packages.android_rotation(90, 0), 0);
        cx.ui.now += 1.;
        packages.android.sync_display(&cx, Rect::new(0., 0., 330., 480.));
        packages.android.event(&mut cx, Event::Confirm);
    }
    assert_eq!(packages.android_rotation(90, 0), 90);
    let app = &mut packages.android;
    let label = |app: &Android| {
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        activity.views()[0].text.clone()
    };
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Click(1));
    assert_eq!(label(app), "Count 1   Restores 0");
    let initial = app.sequence;
    for (height, focused) in [(314., true), (293., true), (248., false), (248., true)] {
        cx.ui.now += 0.25;
        cx.focused = focused;
        app.sync_display(&cx, Rect::new(0., 0., 442., height));
        app.notify_configuration(&mut cx).unwrap();
        assert_eq!(app.sequence, initial);
        assert_eq!(label(app), "Count 1   Restores 0");
    }
    for _ in 0..4 {
        cx.ui.now += 0.1;
        app.notify_configuration(&mut cx).unwrap();
        assert_eq!(label(app), "Count 1   Restores 1");
        assert_eq!(app.sequence, initial.wrapping_add(1));
    }
    cx.ui.now += 1.;
    app.event(&mut cx, Event::Click(1));
    assert_eq!(label(app), "Count 2   Restores 1");
    app.sync_display(&cx, Rect::new(0., 0., 330., 480.));
    app.notify_configuration(&mut cx).unwrap();
    cx.sys.write_file("/home/user/Android/dev.orbita.rotation.apk", b"changed").unwrap();
    cx.ui.now += 0.2;
    assert_eq!(app.notify_configuration(&mut cx), Err(Error::Changed));
    assert_eq!(label(app), "Count 2   Restores 1");
}

#[test]
fn android_display_callback_coalesces_resize_and_rechecks_focus_and_installation() {
    let src = "/home/user/viewport.apk";
    let apk = include_bytes!("../../../../../../orbita-apk/tests/viewport/Viewport.apk");
    let mut desktop = setup();
    desktop.sys.write_file(src, apk).unwrap();
    let mut requests = Vec::new();
    let mut cx = context(&mut desktop, &mut requests);
    let mut app = Android::default();
    assert!(app.route(src, cx.sys));
    app.poll(&mut cx);
    cx.ui.p.scale = 1.;
    cx.ui.theme.mode = crate::tokens::ThemeMode::Dark;
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.sync_display(&cx, Rect::new(0., 0., 330., 480.));
        app.event(&mut cx, Event::Confirm);
    }
    let label = |app: &Android| {
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        activity.views()[0].text.clone()
    };
    let before = label(&app);
    cx.ui.now += 1.;
    for h in [440., 424., 317., 290., 244.] {
        cx.ui.now += 0.035;
        app.sync_display(&cx, Rect::new(0., 0., 415., h));
        app.notify_configuration(&mut cx).unwrap();
        assert_eq!(label(&app), before);
    }
    cx.focused = false;
    cx.ui.now += 0.3;
    app.notify_configuration(&mut cx).unwrap();
    assert_eq!(label(&app), before);
    cx.focused = true;
    app.notify_configuration(&mut cx).unwrap();
    assert_eq!(label(&app), before);
    cx.ui.now += 0.1;
    app.notify_configuration(&mut cx).unwrap();
    let after = label(&app);
    assert_eq!(
        after,
        "401 × 202 px\n401 × 202 dp\n160 dpi\n48 dp = 48 px\nLandscape · Dark\nru"
    );
    cx.ui.theme.mode = crate::tokens::ThemeMode::Light;
    app.sync_display(&cx, Rect::new(0., 0., 415., 244.));
    app.notify_configuration(&mut cx).unwrap();
    cx.ui.now += 0.1;
    app.notify_configuration(&mut cx).unwrap();
    let light = label(&app);
    assert_eq!(light, after.replace("Dark", "Light"));

    app.sync_display(&cx, Rect::new(0., 0., 330., 480.));
    app.notify_configuration(&mut cx).unwrap();
    cx.sys
        .write_file("/home/user/Android/dev.orbita.viewport.apk", b"changed")
        .unwrap();
    cx.ui.now += 0.2;
    assert_eq!(app.notify_configuration(&mut cx), Err(Error::Changed));
    assert_eq!(label(&app), light);
}

#[test]
fn apk_download_phone_forwards_only_the_confirmed_callers_window_key() {
    let mut d = Guest::open(
        "/home/user/Fetch.apk",
        include_bytes!("../../../../../../orbita-apk/tests/fetch/Fetch.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.); // Install, then open.
        d.settle();
    }
    assert_eq!(d.views()[3].text, "Request download");
    let caller = d.0.focused.unwrap();
    for accept in [false, true] {
        d.tap(240., 598.);
        d.settle();
        assert_eq!(d.0.focused, Some(caller));
        assert!(d.0.windows.iter().any(|w| matches!(&w.app,
            App::Packages(app) if w.id == caller && app.android.link.is_some())));
        d.tap(if accept { 349. } else { 120. }, 666.);
        d.settle();
        if !accept {
            assert_eq!(d.0.focused, Some(caller));
            assert!(d.0.windows.iter().all(|w| w.kind() != AppKind::Browser));
        }
    }
    let browser = d.0.windows.iter().find(|w| w.kind() == AppKind::Browser).unwrap();
    assert_eq!(d.0.focused, Some(browser.id));
    assert_ne!(caller, browser.id);
    assert_eq!(d.0.sys.android_catalog().unwrap().len(), 1);
}

#[test]
fn android_activity_lifecycle_follows_focus_not_frame_count_or_shade() {
    let mut d = Guest::open(
        "/home/user/Visits.apk",
        include_bytes!("../../../../../../orbita-apk/tests/visits/Visits.apk"),
    );
    for _ in 0..2 {
        d.tap(340., 944.);
        d.settle();
    }
    let owner = d.0.focused.unwrap();
    let awake = |d: &Guest| d.0.windows.iter().any(|w| w.id == owner
        && matches!(&w.app, App::Packages(p) if p.android_keeps_screen_on()));
    assert_eq!(d.views()[0].text, "Visits 1   Pauses 0");
    assert!(awake(&d));
    d.0.show_center(false);
    d.settle();
    assert_eq!(d.views()[0].text, "Visits 1   Pauses 0");
    assert!(awake(&d));
    for (y, down) in [(1019., true), (520., true), (520., false)] {
        d.frame(Some(Vec2::new(249., y)), down);
    }
    d.settle();
    assert_eq!(d.views()[0].text, "Visits 1   Pauses 0");
    // Even a switch and return with no intervening APK frames counts once.
    d.0.open(AppKind::Calculator, None);
    assert!(!awake(&d));
    assert_eq!(d.views()[0].text, "Paused");
    d.0.focus(owner);
    d.settle();
    assert!(awake(&d));
    assert_eq!(d.views()[0].text, "Visits 2   Pauses 1");
    d.0.open(AppKind::Calculator, None);
    assert!(!awake(&d));
    d.0.sys.write_file("/home/user/Android/dev.orbita.visits.apk", b"changed").unwrap();
    d.0.focus(owner);
    d.settle();
    assert!(matches!(d.page(), Page::Failed(Error::Changed)));
    assert!(!awake(&d));
}
