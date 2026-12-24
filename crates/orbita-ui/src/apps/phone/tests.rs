use super::*;
use crate::{
    input::{FrameInput, KeyEvent, Modifiers, MouseButtons},
    shell::{Settings, Stats},
    system::DemoSystem,
};
use alloc::vec::Vec;
use orbita_mobile::{Registration, Sim};

struct Device {
    app: PhoneApp,
    input: FrameInput,
    ui: Ui,
    requests: Vec<Request>,
    stats: Stats,
    settings: Settings,
    sys: alloc::boxed::Box<dyn crate::system::SystemPort>,
}

impl Device {
    fn new() -> Self {
        let mut ui = Ui::new();
        ui.touch = true;
        ui.look.animations = false;
        let mut d = Self {
            app: PhoneApp::default(),
            input: FrameInput {
                width: 480,
                height: 936,
                scale: 1.,
                time: 5.,
                ..Default::default()
            },
            ui,
            requests: Vec::new(),
            stats: Stats::default(),
            settings: Settings::default(),
            sys: DemoSystem::boxed(),
        };
        d.stats.devices.radio = Some(Radio {
            sim: Sim::Ready,
            registration: Registration::Home,
            simulated: true,
            ..Default::default()
        });
        d.frame();
        d
    }
    fn frame(&mut self) {
        self.input.time += 0.04;
        self.stats.uptime = self.input.time;
        self.ui.begin(&self.input);
        let area = self.ui.screen();
        self.app.ui(
            &mut AppCx {
                ui: &mut self.ui,
                sys: self.sys.as_mut(),
                stats: &self.stats,
                settings: &mut self.settings,
                requests: &mut self.requests,
                focused: true,
                wid: 4,
            },
            area,
        );
        self.ui.end();
        self.input.keys.clear();
        self.input.text.clear();
    }
    fn key(&mut self, key: Key, ctrl: bool) {
        self.input.keys.push(KeyEvent {
            key,
            down: true,
            mods: Modifiers {
                ctrl,
                ..Default::default()
            },
        });
        self.frame();
    }
    fn tap(&mut self, x: f32, y: f32) {
        self.input.mouse = Some(Vec2::new(x, y));
        self.input.buttons = MouseButtons(MouseButtons::LEFT);
        self.frame();
        self.input.buttons = MouseButtons::default();
        self.frame();
    }
}

#[test]
fn prefilling_a_number_never_dials_and_only_an_online_modem_can_call() {
    let mut d = Device::new();
    d.app.prepare(Some("+1 (555)-01"));
    d.frame();
    assert_eq!(d.app.number, "+155501");
    d.ui.clipboard.set_text("22\r\nATH").unwrap();
    d.key(Key::Char('v'), true);
    assert_eq!(d.app.number, "+155501");
    d.ui.clipboard.set_text("4 23-01").unwrap();
    d.key(Key::Char('v'), true);
    assert_eq!(d.app.number, "42301");
    assert!(d.requests.is_empty());
    d.stats.devices.radio.as_mut().unwrap().airplane = true;
    d.key(Key::Enter, false);
    assert!(d.requests.is_empty());
    d.stats.devices.radio.as_mut().unwrap().airplane = false;
    d.key(Key::Enter, false);
    assert_eq!(
        d.requests,
        [Request::Mobile(Action::Dial(
            Number::parse("42301").unwrap()
        ))]
    );
}

#[test]
fn a_recent_tap_only_prefills_then_a_second_tap_places_the_call() {
    let mut d = Device::new();
    let n = Number::parse("555123").unwrap();
    d.stats.recent_calls.push(Record {
        call: Call {
            sequence: 1,
            number: Some(n),
            incoming: false,
            phase: Phase::Active,
            began: 20,
            connected: Some(700),
        },
        clock: None,
        end: Some(End::Remote),
        finished: 3000,
    });
    d.tap(159., 886.);
    assert!(d.app.history);
    d.tap(140., 126.);
    assert!(!d.app.history);
    assert_eq!(d.app.number, n.as_str());
    assert!(d.requests.is_empty());
    d.tap(240., 785.);
    assert_eq!(d.requests, [Request::Mobile(Action::Dial(n))]);
}

#[test]
fn disconnection_or_new_caller_during_a_press_cannot_inherit_an_answer() {
    let mut d = Device::new();
    let call = Call {
        sequence: 11,
        number: None,
        incoming: true,
        phase: Phase::Incoming,
        began: 0,
        connected: None,
    };
    d.stats.devices.radio.as_mut().unwrap().call = Some(call);
    d.frame();
    d.input.mouse = Some(Vec2::new(336., 796.));
    d.input.buttons = MouseButtons(MouseButtons::LEFT);
    d.frame();
    d.stats.devices.radio.as_mut().unwrap().call = Some(Call {
        sequence: 12,
        ..call
    });
    d.input.buttons = MouseButtons::default();
    d.frame();
    assert!(d.requests.is_empty());
    d.tap(336., 796.);
    assert_eq!(d.requests, [Request::Mobile(Action::Answer)]);
}

#[test]
fn keypad_never_exceeds_twenty_digits_and_duration_counts_complete_seconds() {
    let mut app = PhoneApp::default();
    for c in "++12345678901234567890123*#".chars() {
        app.input(c);
    }
    assert_eq!(app.number, "+12345678901234567890");
    assert_eq!(duration(5), "00:05");
    assert_eq!(duration(3723), "1:02:03");
}

#[cfg(feature = "system")]
#[test]
fn tapping_a_saved_contact_requires_a_separate_explicit_call_and_block_confirmation() {
    let mut d = Device::new();
    d.tap(240., 890.);
    assert!(d.app.people.active);
    d.tap(394., 50.);
    d.tap(170., 302.);
    d.input.text.push_str("Лена");
    d.frame();
    d.tap(180., 394.);
    d.input.text.push_str("+1 (202) 555-0123");
    d.frame();
    d.tap(350., 506.);
    let n = Number::parse("+12025550123").unwrap();
    assert_eq!(d.app.people.name(n), Some("Лена"));
    d.tap(381., 611.);
    d.tap(240., 769.);
    assert!(!blocked(d.sys.as_mut(), n));
    d.tap(345., 828.);
    assert!(blocked(d.sys.as_mut(), n));
    d.tap(240., 769.);
    d.tap(115., 828.);
    assert!(blocked(d.sys.as_mut(), n));
    d.tap(91., 611.);
    assert_eq!(d.app.number, n.as_str());
    assert!(d.requests.is_empty());
    assert!(!d.app.people.active);
    d.tap(240., 785.);
    assert_eq!(d.requests, [Request::Mobile(Action::Dial(n))]);
}

#[cfg(feature = "system")]
#[test]
fn a_number_can_be_blocked_without_saving_a_name_and_unblocked_from_the_list() {
    let mut d = Device::new();
    let n = Number::parse("55501").unwrap();
    d.app.prepare(Some(n.as_str()));
    d.frame();
    // Body starts at y=67 with a 161 px footer and 418 px keypad.
    d.tap(240., 203.);
    assert!(d.app.people.active);
    d.tap(240., 769.);
    d.tap(345., 828.);
    assert!(blocked(d.sys.as_mut(), n));
    d.tap(40., 45.);
    d.tap(401., 165.);
    d.tap(101., 227.);
    d.tap(240., 769.);
    d.tap(345., 828.);
    assert!(!blocked(d.sys.as_mut(), n));
    assert!(d.requests.is_empty());
}

#[test]
fn explicit_contacts_entry_cannot_dial_the_previously_entered_number() {
    let mut d = Device::new();
    d.app.prepare(Some("+12025550123"));
    d.app.prepare(Some("contacts"));
    d.key(Key::Enter, false);
    assert!(d.app.people.active);
    assert!(d.requests.is_empty());
    d.app.prepare(Some("history"));
    assert!(d.app.history);
    assert!(!d.app.people.active);
    d.app.prepare(Some("contacts"));
    assert!(!d.app.history);
    assert!(d.app.people.active);
}
