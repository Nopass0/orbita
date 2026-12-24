//! Exercise the native media surface with the same pointer and ownership
//! transitions as a real page. No SDK, network service or copied decoder.
use super::*;

const PAGE: &str = r#"
    <video controls id=screen src=/test.mov style="width:336px;height:224px;display:block"></video>
    <main style="height:3000px;background:#5595ed">Long page</main>
"#;

struct Driver {
    ui: Ui,
    sys: Broker,
    app: BrowserApp,
    width: u32,
    height: u32,
}

impl Driver {
    fn new(page: &str, phone: bool) -> Self {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = phone;
        ui.look.animations = false;
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0] = start(page);
        let mut result = Self {
            ui,
            sys,
            app,
            width: if phone { 390 } else { 960 },
            height: 750,
        };
        result.step(None, false);
        drain(&mut result.app.tabs[0], &mut result.sys);
        result.step(None, false);
        result
    }

    fn step(&mut self, mouse: Option<Vec2>, down: bool) {
        self.input(mouse, down, None)
    }

    fn input(&mut self, mouse: Option<Vec2>, down: bool, command: Option<crate::input::Key>) {
        use crate::input::{Key, KeyEvent, Modifiers};
        let shortcut = command == Some(Key::Char('p'));
        let mods = Modifiers {
            ctrl: shortcut,
            shift: shortcut,
            ..Default::default()
        };
        let input = FrameInput {
            keys: command
                .map(|key| KeyEvent {
                    key,
                    down: true,
                    mods,
                })
                .into_iter()
                .collect(),
            mods,
            time: self.ui.now + 0.032,
            width: self.width,
            height: self.height,
            scale: 1.,
            mouse,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        };
        self.ui.begin(&input);
        self.app.page_with_pip(
            &mut AppCx {
                ui: &mut self.ui,
                sys: &mut self.sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 12,
            },
            Rect::new(0., 0., self.width as f32, self.height as f32),
        );
        self.ui.end();
    }

    fn click(&mut self, at: Vec2) {
        self.step(Some(at), true);
        self.step(Some(at), false);
    }

    fn key(&self) -> u32 {
        self.app.tabs[0].resources.loaded_movie().unwrap().0
    }

    fn player(&self) -> &crate::apps::video::Embedded {
        self.app.tabs[0].resources.loaded_movie().unwrap().2
    }

    fn bounds(&self) -> Rect {
        self.app.tabs[0]
            .resources
            .pip
            .expect("detached video")
            .bounds
    }

    fn open(&mut self) {
        let area = button(&self.app.tabs[0], &self.ui, "screen");
        let trigger = Vec2::new(area.right() - 26., area.y + 26.);
        self.step(Some(trigger), false);
        self.click(trigger);
        self.step(None, false);
    }
}

#[test]
fn pip_press_and_scroll_share_one_owner_and_the_same_video_clock() {
    let _lock = JS_SLOT.lock().unwrap();
    for phone in [false, true] {
        let mut d = Driver::new(PAGE, phone);
        let requests = d.sys.requests.clone();
        let decoder = d.player() as *const _;
        assert!(!d.player().playing());
        d.open();
        let key = d.key();
        let area = d.bounds();
        assert_eq!(
            d.app.tabs[0].pip_node(),
            Some((key, area.w as u16, area.h as u16))
        );
        assert!(!d.player().playing());
        let play = Vec2::new(area.x + 24., area.bottom() - 24.);
        d.step(Some(play), false);
        d.click(play);
        assert!(d.player().playing());
        d.app.tabs[0].scroll = 1000.;
        d.app.tabs[0].visible_scroll = 1000.;
        for _ in 0..4 {
            d.step(None, false)
        }
        assert!(d.player().position() > 0.);
        assert_eq!(decoder, d.player() as *const _);
        d.click(play);
        let paused = d.player().position();
        assert!(!d.player().playing());
        d.step(None, false);
        assert_eq!(d.player().position(), paused);
        d.click(Vec2::new(area.right() - 24., area.y + 24.));
        assert_eq!(d.app.tabs[0].pip_node(), None);
        assert_eq!(requests, d.sys.requests);
    }
}

#[test]
fn pip_move_resize_rotate_and_dismiss_do_not_dispatch_page_clicks() {
    let _lock = JS_SLOT.lock().unwrap();
    let mut d = Driver::new(PAGE, true);
    d.open();
    let before = d.bounds();
    d.step(Some(before.center()), true);
    d.step(Some(Vec2::new(1., 4.)), true);
    d.step(Some(Vec2::new(1., 4.)), false);
    d.step(None, false);
    let top = d.bounds();
    assert!(top.x < before.x && top.y < before.y && top.y >= 0.);
    d.click(top.center());
    d.click(top.center());
    d.step(None, false);
    assert!(d.bounds().w > top.w);
    d.width = 1040;
    d.height = 480;
    d.step(None, false);
    let area = d.bounds();
    assert!(area.x >= 0. && area.y >= 0. && area.right() <= 1040. && area.bottom() <= 480.);
    d.click(Vec2::new(area.x + 24., area.bottom() - 24.));
    assert!(d.player().playing());
    d.click(Vec2::new(area.x + 24., area.y + 24.));
    assert_eq!(d.app.tabs[0].pip_node(), None);
    assert!(!d.player().playing());
    assert_eq!(d.app.tabs[0].scroll, 0.);
}

#[test]
fn pip_revokes_on_hide_cancel_disabled_attribute_and_invalid_owner() {
    let _lock = JS_SLOT.lock().unwrap();
    let mut d = Driver::new(PAGE, false);
    let key = d.key();
    assert!(!d.app.tabs[0].request_pip(Some(u32::MAX)));
    assert!(d.app.tabs[0].request_pip(Some(key)));
    d.app.freeze_media();
    assert!(d.app.tabs[0].pip_node().is_none());
    d.app.tabs[0].session.hidden = true;
    assert!(!d.app.tabs[0].request_pip(Some(key)));
    d.app.tabs[0].session.hidden = false;
    assert!(d.app.tabs[0].request_pip(Some(key)));
    d.app.tabs[0].cancel(&mut d.sys);
    assert!(d.app.tabs[0].pip_node().is_none());
    let mut d = Driver::new(
        &PAGE.replace("controls", "controls disablepictureinpicture"),
        false,
    );
    let key = d.key();
    d.open();
    assert!(d.app.tabs[0].pip_node().is_none());
    assert!(!d.app.tabs[0].request_pip(Some(key)));
}

#[test]
fn pip_keyboard_and_inline_button_return_without_navigating() {
    use crate::input::Key;
    let _lock = JS_SLOT.lock().unwrap();
    for phone in [true, false] {
        let mut d = Driver::new(PAGE, phone);
        let tab = &d.app.tabs[0];
        let url = String::from(tab.url());
        let src = button(tab, &d.ui, "screen");
        let requests = d.sys.requests.len();
        d.input(None, false, Some(Key::Char('p')));
        assert!(d.app.tabs[0].pip_node().is_some());
        d.input(None, false, Some(Key::Escape));
        assert!(d.app.tabs[0].pip_node().is_none());
        d.input(None, false, Some(Key::Char('p')));
        assert!(d.app.tabs[0].pip_node().is_some());
        d.click(src.center());
        assert!(d.app.tabs[0].pip_node().is_none());
        assert!(!d.player().playing());
        assert_eq!(d.app.tabs[0].url(), url);
        assert_eq!(d.sys.requests.len(), requests);
    }
}
