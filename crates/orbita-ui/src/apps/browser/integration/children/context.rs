use super::*;
use crate::input::{Key, KeyEvent};

const IMAGE: &str = r#"<a href="/page"><picture>
<source media="(max-width:480px)" srcset="/phone.png">
<img id="image" src="/mark.png" srcset="/wide.png 1x, /retina.png 2x"
 alt="Blue sky" width=120 height=72></picture></a>"#;

struct Page {
    tab: Tab,
    ui: Ui,
    sys: Broker,
    position: Vec2,
    width: u32,
}

impl Page {
    fn new(html: &str, touch: bool) -> Self {
        let mut ui = Ui::new();
        ui.touch = touch;
        ui.look.animations = false;
        let mut tab = start(html);
        let mut sys = Broker::default();
        let width = if touch { 390 } else { 980 };
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let position = button(&tab, &ui, "image").center();
        Self {
            tab,
            ui,
            sys,
            position,
            width,
        }
    }

    fn show(&mut self, buttons: u8, keys: &[Key]) {
        let input = FrameInput {
            width: self.width,
            height: 750,
            scale: 1.,
            time: self.ui.now + 0.11,
            mouse: Some(self.position),
            buttons: MouseButtons(buttons),
            keys: keys
                .iter()
                .map(|key| KeyEvent {
                    key: *key,
                    down: true,
                    mods: Modifiers::default(),
                })
                .collect(),
            ..Default::default()
        };
        self.ui.begin(&input);
        self.ui.route_popup_keyboard();
        self.tab.ui(
            &mut AppCx {
                ui: &mut self.ui,
                sys: &mut self.sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 12,
            },
            Rect::new(0., 0., self.width as f32, 750.),
        );
        self.ui.draw_popup();
        self.ui.end();
    }

    fn open(&mut self) {
        if self.ui.touch {
            for _ in 0..6 {
                self.show(MouseButtons::LEFT, &[]);
            }
        } else {
            self.show(MouseButtons::RIGHT, &[]);
        }
        self.show(0, &[]);
        assert!(self.ui.popup.is_some());
        assert!(self.tab.child.is_none());
        assert_eq!(self.tab.url(), BASE);
    }
}

#[test]
fn menu_copies_the_displayed_picture_source_or_alt_text_without_navigation() {
    for touch in [false, true] {
        for description in [false, true] {
            let mut page = Page::new(IMAGE, touch);
            page.open();
            assert_eq!(page.ui.popup.as_ref().unwrap().items.len(), 5);
            if description {
                page.show(0, &[Key::End, Key::Enter]);
            } else {
                page.show(0, &[Key::End, Key::Up, Key::Enter]);
            }
            assert!(page.ui.popup.is_none());
            let expected = if description {
                "Blue sky"
            } else if touch {
                "https://example.test/phone.png"
            } else {
                "https://example.test/wide.png"
            };
            assert_eq!(page.ui.clipboard.text(), expected);
            assert!(page.tab.child.is_none());
            assert_eq!(page.sys.requests.len(), 1);
            assert_eq!(page.tab.url(), BASE);
        }
    }
}

#[test]
fn new_tab_respects_private_mode_and_uses_the_selected_action() {
    for touch in [false, true] {
        let mut page = Page::new(IMAGE, touch);
        page.tab.private = true;
        page.open();
        if touch {
            page.show(0, &[Key::Down, Key::Down, Key::Enter]);
        } else {
            page.show(0, &[Key::Enter]);
        }
        assert!(page.tab.child.is_some());
        let (app, requests) = follow(page.tab, &mut page.sys, &mut page.ui, true);
        assert!(requests.is_empty());
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tabs[1].private);
        assert_eq!(
            app.tabs[1].url(),
            if touch {
                "https://example.test/phone.png"
            } else {
                "https://example.test/page"
            }
        );
    }
}

#[test]
fn menu_discards_changed_targets_and_never_treats_a_drag_as_a_hold() {
    let mut page = Page::new(IMAGE, false);
    page.open();
    let anchor = page
        .tab
        .document
        .tree
        .nodes
        .iter_mut()
        .find(|n| n.tag == "a")
        .unwrap();
    anchor
        .attrs
        .iter_mut()
        .find(|(k, _)| k == "href")
        .unwrap()
        .1 = "/changed".into();
    page.show(0, &[Key::Enter]);
    assert!(page.tab.child.is_none());
    assert_eq!(page.tab.url(), BASE);

    let mut page = Page::new(IMAGE, true);
    page.show(MouseButtons::LEFT, &[]);
    page.position.x += 14.;
    for _ in 0..7 {
        page.show(MouseButtons::LEFT, &[]);
    }
    assert!(page.ui.popup.is_none());
    page.show(0, &[]);
    assert!(page.tab.child.is_none());
    assert_eq!(page.tab.url(), BASE);
    assert_eq!(page.sys.requests.len(), 1);
}

#[test]
fn unsupported_sources_offer_only_the_literal_description() {
    let mut page = Page::new(
        r#"<a href="file:///notes"><img id="image" alt="Waiting"
        width=100 height=48 src="file:///private.png"></a>"#,
        false,
    );
    page.open();
    assert_eq!(page.ui.popup.as_ref().unwrap().items.len(), 1);
    page.show(0, &[Key::Enter]);
    assert_eq!(page.ui.clipboard.text(), "Waiting");
    assert!(page.sys.requests.is_empty());
    assert!(page.tab.child.is_none());
}
