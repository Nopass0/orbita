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
        let shortcut = matches!(command, Some(Key::Char('p' | 'u')));
        let mods = Modifiers {
            ctrl: shortcut || command == Some(Key::Tab),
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
        let mut cx = AppCx {
            ui: &mut self.ui,
            sys: &mut self.sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 12,
        };
        let body = Rect::new(0., 0., self.width as f32, self.height as f32);
        if self.app.fullscreen_video() || cx.ui.fullscreen.is_some() {
            self.app.ui(&mut cx, body);
        } else {
            self.app.page_with_pip(&mut cx, body);
        }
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
fn pip_seek_uses_the_original_player_and_commits_only_on_release() {
    let _lock = JS_SLOT.lock().unwrap();
    for phone in [false, true] {
        let mut d = Driver::new(PAGE, phone);
        d.open();
        let area = d.bounds();
        let decoder = d.player() as *const _;
        let requests = d.sys.requests.clone();
        let initial = d.player().position();
        let center = Vec2::new(area.center().x, area.bottom() - 26.);
        d.step(Some(center), true);
        for dx in [-18., 18., -14., 14.] {
            d.step(Some(Vec2::new(center.x + dx, center.y)), true);
            assert_eq!(d.player().position(), initial);
            assert_eq!(d.bounds(), area);
        }
        d.step(Some(center), false);
        let halfway = d.player().duration() / 2.;
        assert!((d.player().position() - halfway).abs() < 0.001);
        assert!(!d.player().playing() && d.player().muted());
        // Lifting the finger away from the bar cancels the drag.
        d.step(Some(Vec2::new(center.x - 18., center.y)), true);
        d.step(Some(area.center()), false);
        assert!((d.player().position() - halfway).abs() < 0.001);
        assert_eq!(d.bounds(), area);
        assert_eq!(d.player() as *const _, decoder);
        assert_eq!(d.sys.requests, requests);
        assert_eq!(d.app.tabs[0].scroll, 0.);
        d.input(None, false, Some(crate::input::Key::Escape));
        assert!(d.app.tabs[0].pip_node().is_none());
        assert!((d.player().position() - halfway).abs() < 0.001);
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
fn playback_shortcut_reaches_the_inline_player_through_the_pip_handler() {
    use crate::input::Key;
    let _lock = JS_SLOT.lock().unwrap();
    let mut d = Driver::new(PAGE, false);
    let requests = d.sys.requests.len();
    assert!(!d.player().playing());
    d.input(None, false, Some(Key::Char('u')));
    assert!(d.app.tabs[0].pip_node().is_none());
    assert!(d.player().playing() && d.player().muted());
    assert_eq!(d.sys.requests.len(), requests);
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

#[cfg(feature = "system")]
mod window {
    use super::*;
    use crate::{
        Desktop,
        apps::{App, AppKind},
        input::{Key, KeyEvent, Modifiers},
        shell::win_key,
        system::DemoSystem,
    };

    struct Guest {
        d: Desktop,
        w: u64,
        input: FrameInput,
    }

    impl Guest {
        fn new(phone: bool) -> Self {
            let mut d = Desktop::new(DemoSystem::boxed());
            d.settings.sounds = false;
            d.settings.look.animations = false;
            d.settings.mixer.pcm = true;
            if phone {
                d.enable_phone();
            }
            let film = "/home/user/Spiral.mov";
            d.sys.write_file(film, MOV).unwrap();
            let w = d.open(AppKind::Browser, Some(film));
            let mut guest = Self {
                d,
                w,
                input: FrameInput {
                    time: 3.,
                    width: if phone { 390 } else { 1180 },
                    height: if phone { 844 } else { 820 },
                    scale: 1.,
                    ..Default::default()
                },
            };
            for _ in 0..24 {
                guest.frame()
            }
            guest.input.mods = Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            };
            guest.input.keys.push(KeyEvent {
                key: Key::Char('p'),
                down: true,
                mods: guest.input.mods,
            });
            guest.frame();
            guest.input.mods = Modifiers::default();
            guest.input.keys.clear();
            guest.frame();
            assert!(!guest.browser().picture_pinned(win_key(w, 0)));
            guest
        }
        fn frame(&mut self) {
            self.input.time += 1. / 60.;
            self.d.frame_without_cursor(&self.input);
        }
        fn browser(&self) -> &BrowserApp {
            let App::Browser(app) = &self.d.windows.iter().find(|w| w.id == self.w).unwrap().app
            else {
                panic!()
            };
            app
        }
        fn browser_mut(&mut self) -> &mut BrowserApp {
            let App::Browser(app) = &mut self
                .d
                .windows
                .iter_mut()
                .find(|w| w.id == self.w)
                .unwrap()
                .app
            else {
                panic!()
            };
            app
        }
        fn shortcut(&mut self, key: Key, alt: bool) {
            let mods = Modifiers {
                alt,
                ..Default::default()
            };
            self.input.mods = mods;
            self.input.keys.push(KeyEvent {
                key,
                down: true,
                mods,
            });
            self.frame();
            self.input.mods = Modifiers::default();
            self.input.keys.clear();
            self.frame();
        }
        fn expand(&mut self) {
            self.browser_mut().close_pip();
            self.frame();
            let tab = &mut self.browser_mut().tabs[0];
            let key = tab.resources.visible_video.expect("visible movie");
            assert!(tab.request_fullscreen(Some(key)));
            self.frame();
            self.frame();
            assert_eq!(self.d.ui.fullscreen, Some(win_key(self.w, 0)));
        }
        fn clip(&self) -> &crate::apps::video::Embedded {
            self.browser().tabs[0].resources.loaded_movie().unwrap().2
        }
        fn rect(&self) -> Rect {
            self.browser().tabs[0]
                .resources
                .pip
                .expect("attached movie")
                .bounds
        }
        fn click(&mut self, p: Vec2) {
            self.input.mouse = Some(p);
            self.frame();
            self.input.buttons = MouseButtons(MouseButtons::LEFT);
            self.frame();
            self.input.buttons = MouseButtons::default();
            self.frame();
        }
        fn pin(&mut self) {
            let r = self.rect();
            self.click(Vec2::new(r.center().x, r.y + 24.));
            self.frame();
            assert!(self.browser().picture_pinned(win_key(self.w, 0)));
            assert!(!self.browser().picture_pinned(win_key(self.w + 1, 0)));
        }
    }

    #[test]
    fn browser_fullscreen_yields_to_desktop_escape_window_switch_and_media_freeze() {
        let mut guest = Guest::new(false);
        let other = guest.d.open(AppKind::Calculator, None);
        guest.d.set_minimized(guest.w, false);
        guest.frame();
        assert_eq!(guest.d.focused, Some(guest.w));
        guest.expand();
        guest.shortcut(Key::Escape, false);
        assert!(guest.d.ui.fullscreen.is_none());
        assert!(!guest.browser().fullscreen_video());
        guest.expand();
        guest.shortcut(Key::Tab, true);
        assert_eq!(guest.d.focused, Some(other));
        assert!(guest.d.ui.fullscreen.is_none());
        assert!(!guest.browser().fullscreen_video());
        guest.d.set_minimized(guest.w, false);
        guest.frame();
        guest.expand();
        // Same revocation used by Desktop::enter_protected_screen.
        guest.d.ui.fullscreen = None;
        guest.browser_mut().freeze_media();
        assert!(!guest.browser().fullscreen_video());
        guest.frame();
        assert!(guest.d.ui.fullscreen.is_none());
        assert!(!guest.browser().fullscreen_video());
    }
    #[test]
    fn pip_native_pin_survives_minimize_and_owns_its_sound_without_focusing_the_page() {
        for phone in [false, true] {
            let mut guest = Guest::new(phone);
            guest.pin();
            guest.d.set_minimized(guest.w, true);
            let other = guest.d.open(AppKind::Calculator, None);
            for _ in 0..5 {
                guest.frame()
            }
            assert_eq!(guest.d.focused, Some(other));
            let r = guest.rect();
            guest.click(Vec2::new(r.right() - 24., r.bottom() - 24.));
            assert!(!guest.clip().muted());
            guest.click(Vec2::new(r.x + 24., r.bottom() - 24.));
            // First frame after resume establishes the source clock.
            // Keep the test well inside the 250 ms fixture.
            for _ in 0..3 {
                guest.frame();
            }
            assert!(guest.clip().playing());
            assert!(guest.clip().position() > 0.);
            assert_eq!(guest.d.focused, Some(other));
            assert_eq!(guest.d.windows.len(), 2);
            guest.click(Vec2::new(r.right() - 24., r.y + 24.));
            guest.frame();
            assert!(guest.browser().tabs[0].pip_node().is_none());
            assert_eq!(guest.d.focused, Some(guest.w));
            assert!(guest.clip().playing());
            guest.d.set_minimized(guest.w, true);
            let time = guest.clip().position();
            for _ in 0..3 {
                guest.frame()
            }
            assert_eq!(guest.clip().position(), time);
        }
    }

    #[test]
    fn pinned_seek_above_another_window_keeps_its_focus_and_decoder() {
        for phone in [false, true] {
            let mut guest = Guest::new(phone);
            guest.pin();
            guest.d.set_minimized(guest.w, true);
            let other = guest.d.open(AppKind::Calculator, None);
            for _ in 0..5 {
                guest.frame();
            }
            let r = guest.rect();
            let decoder = guest.clip() as *const _;
            guest.click(Vec2::new(r.center().x, r.bottom() - 26.));
            assert_eq!(guest.d.focused, Some(other));
            assert!(guest.browser().picture_pinned(win_key(guest.w, 0)));
            assert_eq!(guest.clip() as *const _, decoder);
            assert!((guest.clip().position() - guest.clip().duration() / 2.).abs() < 0.001);
            assert!(!guest.clip().playing() && guest.clip().muted());
            assert_eq!(guest.rect(), r);
        }
    }

    #[test]
    fn pip_global_close_cannot_reopen_browser_or_start_playback_on_resume() {
        let mut guest = Guest::new(true);
        guest.pin();
        guest.d.set_minimized(guest.w, true);
        guest.frame();
        let r = guest.rect();
        guest.click(Vec2::new(r.x + 24., r.bottom() - 24.));
        guest.click(Vec2::new(r.x + 24., r.y + 24.));
        guest.frame();
        assert!(guest.d.focused.is_none());
        assert!(!guest.clip().playing());
        assert!(guest.browser().tabs[0].pip_node().is_none());
        guest.d.set_minimized(guest.w, false);
        guest.frame();
        assert!(!guest.clip().playing());
    }
}

#[test]
fn pip_private_tab_cannot_acquire_shell_presentation_and_epoch_change_revokes_it() {
    let _lock = JS_SLOT.lock().unwrap();
    let mut d = Driver::new(PAGE, true);
    d.app.tabs[0].private = true;
    d.open();
    let r = d.bounds();
    let pin = Vec2::new(r.center().x, r.y + 24.);
    d.click(pin);
    assert!(!d.app.picture_pinned(12));
    d.app.tabs[0].private = false;
    d.click(pin);
    assert!(d.app.picture_pinned(12));
    d.app.tabs[0].epoch += 1;
    assert!(!d.app.picture_pinned(12));
    d.app.revoke_picture();
    assert!(d.app.tabs[0].pip_node().is_none());
}

impl Driver {
    fn expand(&mut self) {
        let area = button(&self.app.tabs[0], &self.ui, "screen");
        let trigger = Vec2::new(area.right() - 72., area.y + 26.);
        self.step(Some(trigger), false);
        self.click(trigger);
        self.step(None, false);
        assert!(self.app.fullscreen_video());
        assert_eq!(self.ui.fullscreen, (!self.ui.touch).then_some(12));
    }
}

#[test]
fn fullscreen_controls_keep_the_decoder_viewport_and_position_and_release_the_owner() {
    use crate::input::Key;
    let _lock = JS_SLOT.lock().unwrap();
    for phone in [false, true] {
        let mut d = Driver::new(PAGE, phone);
        let requests = d.sys.requests.clone();
        let decoder = d.player() as *const _;
        let original = button(&d.app.tabs[0], &d.ui, "screen");
        d.expand();
        assert!(!d.player().playing());
        assert!(d.app.tabs[0].pip_node().is_none());
        d.input(None, false, Some(Key::Space));
        d.step(None, false);
        assert!(d.player().playing());
        d.input(None, false, Some(Key::Space));
        let position = d.player().position();
        assert!(position > 0.);
        if phone {
            d.step(Some(Vec2::new(185., 240.)), true);
            d.step(Some(Vec2::new(180., 400.)), true);
            d.step(Some(Vec2::new(180., 410.)), false);
        } else {
            // Global Escape clears the compositor owner before app dispatch.
            d.ui.fullscreen = None;
            d.step(None, false);
        }
        d.step(None, false);
        assert!(!d.app.fullscreen_video());
        assert_eq!(d.ui.fullscreen, None);
        assert_eq!(d.app.active, 0);
        assert_eq!(button(&d.app.tabs[0], &d.ui, "screen"), original);
        assert_eq!(decoder, d.player() as *const _);
        assert_eq!(position, d.player().position());
        assert!(!d.player().playing());
        d.expand();
        d.click(Vec2::new(26., 27.));
        assert!(!d.app.fullscreen_video());
        d.step(None, false);
        d.expand();
        d.input(None, false, Some(Key::Escape));
        assert!(!d.app.fullscreen_video());
        assert_eq!(requests, d.sys.requests);
    }
}

#[test]
fn fullscreen_switching_tabs_does_not_grant_the_next_document_the_screen() {
    let _lock = JS_SLOT.lock().unwrap();
    let mut d = Driver::new(PAGE, false);
    d.app.tabs.push(Tab::blank(1));
    d.expand();
    d.input(None, false, Some(crate::input::Key::Tab));
    assert_eq!(d.app.active, 1);
    assert!(
        d.app
            .tabs
            .iter()
            .all(|tab| tab.resources.fullscreen.is_none())
    );
    assert!(d.ui.fullscreen.is_none());
}

#[test]
fn fullscreen_needs_a_visible_movie_and_native_click_and_resolves_after_presentation() {
    let _lock = JS_SLOT.lock().unwrap();
    let html = r##"
        <div id=box><video id=screen src=/test.mov style="width:290px;height:180px;display:block"></video></div>
        <button id=raise style="display:block;width:130px;height:46px">Expand</button>
        <script>
            const film = document.querySelector("#screen");
            const box = document.querySelector("#box");
            let trace = "";
            film.addEventListener("loadedmetadata", () =>
                film.requestFullscreen().catch(e=>document.title=e.name));
            document.addEventListener("fullscreenchange", () => {
                trace += document.fullscreenElement===box ? "in" : "out";
                document.title=trace;
            });
            document.querySelector("#raise").addEventListener("click", async () => {
                try {
                    await box.requestFullscreen();
                    document.title=trace+String(document.fullscreenEnabled && document.fullscreenElement===box);
                } catch(e) { document.title="unexpected "+e.name }
            });
        </script>"##;
    let mut d = Driver::new(html, false);
    drain(&mut d.app.tabs[0], &mut d.sys);
    assert_eq!(d.app.tabs[0].document.title, "TypeError");
    assert!(!d.app.fullscreen_video());
    d.step(None, false);
    let key = d.key();
    d.app.tabs[0].session.hidden = true;
    assert!(!d.app.tabs[0].request_fullscreen(Some(key)));
    d.app.tabs[0].session.hidden = false;
    d.app.tabs[0].resources.visible_video = None;
    assert!(!d.app.tabs[0].request_fullscreen(Some(key)));
    d.step(None, false);
    let point = button(&d.app.tabs[0], &d.ui, "raise").center();
    d.click(point);
    drain(&mut d.app.tabs[0], &mut d.sys);
    assert!(d.app.fullscreen_video());
    assert_eq!(d.app.tabs[0].document.title, "TypeError");
    d.step(None, false);
    drain(&mut d.app.tabs[0], &mut d.sys);
    assert_eq!(
        d.app.tabs[0].document.title, "intrue",
        "{:?}",
        d.app.tabs[0].session.fault
    );
    assert!(!d.player().playing());
    d.input(None, false, Some(crate::input::Key::Escape));
    drain(&mut d.app.tabs[0], &mut d.sys);
    assert_eq!(d.app.tabs[0].document.title, "inout");
    assert!(d.ui.fullscreen.is_none());
    assert_eq!(d.sys.requests, ["https://example.test/test.mov"]);
}
