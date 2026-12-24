//! Real tap routing through the same phone shell and keyboard as QEMU.
use super::*;
use crate::input::MouseButtons;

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
