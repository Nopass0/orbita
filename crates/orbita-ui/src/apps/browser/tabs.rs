//! Four independent readers, sharing bookmarks, downloads and a single
//! network slot. Background work never replaces the foreground document.
use super::{Media, Tab, location};
use crate::{
    apps::{AppCx, Request},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    system::SystemPort,
    tokens::{radius, text},
    ui::{CursorKind, id2},
};
use alloc::{vec, vec::Vec};

const MAX_TABS: usize = 4;

/// One browser window. Each tab retains a bounded source, history, viewport
/// and find state. Background transfers are advanced by the desktop.
pub struct BrowserApp {
    tabs: Vec<Tab>,
    active: usize,
}

impl BrowserApp {
    /// Open the home page, a literal file path or an HTTP URL.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self {
            tabs: vec![Tab::new(arg, sys)],
            active: 0,
        }
    }

    pub(crate) fn multiple_tabs(&self) -> bool {
        self.tabs.len() > 1
    }

    /// Current transfer ticket and byte counts, including an inactive tab.
    pub fn transfer(&self) -> Option<(u64, usize, Option<usize>)> {
        self.tabs.iter().find_map(Tab::transfer)
    }

    /// Advance the single outstanding transfer by one nonblocking step.
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        self.tabs.iter_mut().any(|tab| tab.poll(sys))
    }

    /// Release pending work when closing this window or cancelling its notice.
    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        for tab in &mut self.tabs {
            tab.cancel(sys);
        }
    }

    fn select(&mut self, index: usize) {
        if index == self.active {
            return;
        }
        // Lists belong to the window and live on the active tab only.
        let old = &mut self.tabs[self.active];
        let (downloads, bookmarks) = (
            core::mem::take(&mut old.downloads),
            core::mem::take(&mut old.bookmarks),
        );
        let (zoom, css) = (old.zoom, old.use_css);
        self.active = index;
        let new = &mut self.tabs[index];
        new.downloads = downloads;
        new.bookmarks = bookmarks;
        new.zoom = zoom;
        if new.use_css != css {
            new.use_css = css;
            if new.source.as_ref().is_some_and(|s| s.kind == Media::Html) {
                new.problem = new.parse().err();
            }
        }
    }

    fn close(&mut self, index: usize, sys: &mut dyn SystemPort) {
        if self.tabs.len() == 1 {
            return;
        }
        self.tabs[index].cancel(sys);
        if self.active == index {
            self.select(if index + 1 < self.tabs.len() {
                index + 1
            } else {
                index - 1
            });
        }
        self.tabs.remove(index);
        if self.active > index {
            self.active -= 1;
        }
    }

    fn add(&mut self) -> bool {
        let Some(slot) = (0..MAX_TABS as u64).find(|s| self.tabs.iter().all(|t| t.slot != *s))
        else {
            return false;
        };
        let mut tab = Tab::blank(slot);
        tab.language = self.tabs[self.active].language;
        tab.problem = tab.start_page().err();
        self.tabs.push(tab);
        self.select(self.tabs.len() - 1);
        true
    }

    /// Draw the tab bar and only the currently selected reader.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let count = self.tabs.len();
        let scope = cx.id("browser-tabs");
        let lang = cx.settings.language;
        let mut add = false;
        let (mut choose, mut close) = (None, None);
        let ui = &mut *cx.ui;
        if cx.focused && !ui.keys_taken && ui.popup.is_none() && !ui.input.mods.alt {
            if ui.input.ctrl('t') {
                add = true;
            } else if count > 1 && ui.input.ctrl('w') {
                close = Some(self.active);
            } else if count > 1 && ui.input.mods.ctrl && ui.input.pressed(Key::Tab) {
                let step = if ui.input.mods.shift { count - 1 } else { 1 };
                choose = Some((self.active + step) % count);
            }
        }
        let mut content = body;
        if body.w >= 164. && body.h >= 150. {
            let (strip, rest) = body.split_top(36.);
            content = rest;
            let strip = strip.inset_xy(10., 0.);
            let width = ((strip.w - 32.) / count as f32).min(220.);
            for (index, tab) in self.tabs.iter().enumerate() {
                let r = Rect::new(
                    strip.x + width * index as f32,
                    strip.y + 4.,
                    width - 3.,
                    32.,
                );
                let id = id2(scope, tab.slot);
                let (label, x) = if width >= 92. || (self.active == index && width >= 52.) {
                    r.split_right(28.)
                } else {
                    (r, Rect::ZERO)
                };
                let selected = index == self.active;
                let hit = ui.interact(id, label);
                if hit.clicked {
                    choose = Some(index);
                }
                let t = ui.theme;
                let h = ui.hover_t(id, hit.hovered);
                let bg = if selected {
                    t.accent_soft
                } else {
                    t.surface_sunken.mix(t.accent_soft, h)
                };
                ui.p.rect(r, radius::SM, Paint::Solid(bg));
                if selected {
                    ui.p.stroke_rect(r, radius::SM, 1., t.accent_line);
                }
                let title = if tab.url() == location::HOME {
                    lang.text("Начало", "Home")
                } else if tab.document.title.is_empty() {
                    tab.url()
                } else {
                    &tab.document.title
                };
                if hit.hovered {
                    ui.cursor = CursorKind::Hand;
                    ui.show_tooltip(title, r);
                }
                let mut caption = label.inset_xy(6., 0.);
                if caption.w > 70. || tab.pending.is_some() {
                    let (glyph, trimmed) = caption.split_left(20.);
                    let icon = if tab.pending.is_some() {
                        Icon::IDownload
                    } else if tab.url().starts_with('/') {
                        Icon::IFile
                    } else {
                        Icon::IGlobe
                    };
                    ui.icon(icon, glyph.center_box(14., 14.), t.accent_text);
                    caption = trimmed;
                }
                if caption.w > 12. {
                    let text = ui.p.ellipsize(&text::LABEL_SM, title, caption.w);
                    ui.p.text_in(
                        caption,
                        &text::LABEL_SM,
                        &text,
                        if selected { t.accent_text } else { t.ink },
                        0.,
                    );
                }
                if x.w > 0.
                    && ui
                        .icon_button(id2(id, 9), x.center_box(24., 24.), Icon::IClose, false)
                        .clicked
                {
                    close = Some(index);
                }
            }
            let plus = Rect::new(strip.x + width * count as f32, strip.y + 4., 32., 32.);
            let r = ui.icon_button(id2(scope, 32), plus, Icon::IPlus, false);
            if r.hovered {
                ui.show_tooltip(lang.text("Новая вкладка  Ctrl+T", "New tab  Ctrl+T"), plus);
            }
            add |= r.clicked;
        }
        if close.is_some() || choose.is_some() || add {
            if let Some(index) = close {
                if count == 1 {
                    cx.requests.push(Request::CloseSelf);
                    return;
                }
                self.close(index, cx.sys);
            } else if let Some(index) = choose {
                self.select(index);
            } else if !self.add() {
                cx.notify(Notice::new(
                    lang.text("Вкладки", "Tabs"),
                    lang.text(
                        "Открыто четыре вкладки. Закройте одну для продолжения.",
                        "Four tabs open. Close one to continue.",
                    ),
                    Status::Info,
                ));
                add = false;
            }
            cx.ui.focus = None;
            cx.ui.keys_taken = true;
            cx.ui.anims.mark_active();
            if add {
                cx.ui.focus = Some(id2(cx.id("browser"), 1));
                let address = &mut self.tabs[self.active].address;
                address.cursor = address.text.chars().count();
                address.anchor = 0;
            }
        }
        let busy = self
            .tabs
            .iter()
            .enumerate()
            .any(|(i, t)| i != self.active && t.pending.is_some());
        let current = &mut self.tabs[self.active];
        current.transport_busy = busy;
        current.ui(cx, content);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Problem, tests::Transport};
    use super::*;
    use crate::{
        input::{FrameInput, KeyEvent, Modifiers},
        shell::{Settings, Stats},
        system::DemoSystem,
        ui::Ui,
    };

    fn system() -> Transport {
        Transport {
            inner: DemoSystem::boxed(),
            ticket: 0,
            polls: 0,
            cancelled: Vec::new(),
        }
    }

    #[test]
    fn retained_tabs_cap_memory_and_background_request_ownership() {
        let mut sys = system();
        let mut browser = BrowserApp::new(Some("http://10.0.2.2/"), &mut sys);
        assert!(browser.add());
        assert!(browser.poll(&mut sys));
        assert_eq!(browser.transfer(), Some((1, 5, None)));
        assert!(browser.poll(&mut sys));
        assert!(browser.transfer().is_none());
        assert_eq!(browser.tabs[0].document.title, "T");
        browser.select(0);
        browser.tabs[0].scroll = 302.;
        browser.tabs[0].address = crate::ui::TextEdit::new("draft");
        browser.select(1);
        browser.tabs[1].downloads.push("/home/user/a.txt".into());
        assert!(browser.add());
        assert!(browser.add());
        assert!(!browser.add());
        assert_eq!(browser.tabs.len(), 4);
        browser.select(0);
        let first = &browser.tabs[0];
        assert_eq!(first.document.title, "T");
        assert_eq!(first.address.text, "draft");
        assert_eq!(first.scroll, 302.);
        assert_eq!(first.downloads, ["/home/user/a.txt"]);
        assert_eq!(sys.ticket, 1);
        browser.tabs[0].navigate("http://10.0.2.2/a", &mut sys);
        browser.select(3);
        browser.close(0, &mut sys);
        assert_eq!(browser.active, 2);
        assert_eq!(sys.cancelled, [2]);
        browser.tabs[2].navigate("http://10.0.2.2/b", &mut sys);
        browser.select(1);
        browser.cancel(&mut sys);
        browser.cancel(&mut sys);
        assert_eq!(sys.cancelled, [2, 3]);
        assert_eq!(browser.tabs[2].problem, Some(Problem::Cancelled));
    }

    #[test]
    fn keyboard_new_switch_close_and_single_ticket_from_real_frames() {
        let mut sys = system();
        let mut app = BrowserApp::new(Some("http://10.0.2.2/"), &mut sys);
        let mut ui = Ui::new();
        let mut settings = Settings::default();
        let mut frame =
            |app: &mut BrowserApp, sys: &mut Transport, key: Key, shift: bool, text: &str| {
                let mods = Modifiers {
                    ctrl: key != Key::Enter,
                    shift,
                    ..Default::default()
                };
                ui.begin(&FrameInput {
                    time: ui.now + 0.2,
                    width: 900,
                    height: 620,
                    scale: 1.,
                    mods,
                    keys: vec![KeyEvent {
                        key,
                        down: true,
                        mods,
                    }],
                    text: text.into(),
                    ..Default::default()
                });
                let mut requests = Vec::new();
                app.ui(
                    &mut AppCx {
                        ui: &mut ui,
                        sys,
                        settings: &mut settings,
                        stats: &Stats::default(),
                        requests: &mut requests,
                        focused: true,
                        wid: 15,
                    },
                    Rect::new(0., 0., 900., 590.),
                );
                ui.end();
                requests
            };
        frame(&mut app, &mut sys, Key::Char('t'), false, "");
        assert!(app.multiple_tabs());
        frame(
            &mut app,
            &mut sys,
            Key::Enter,
            false,
            "http://10.0.2.2/other",
        );
        assert_eq!(app.tabs[1].url(), "http://10.0.2.2/other");
        assert!(matches!(app.tabs[1].problem, Some(Problem::Transport(_))));
        assert_eq!(sys.ticket, 1);
        frame(&mut app, &mut sys, Key::Tab, true, "");
        assert_eq!(app.active, 0);
        frame(&mut app, &mut sys, Key::Tab, false, "");
        assert_eq!(app.active, 1);
        frame(&mut app, &mut sys, Key::Char('w'), false, "");
        assert!(!app.multiple_tabs());
        assert_eq!(app.active, 0);
        assert_eq!(app.transfer(), Some((1, 0, None)));
        assert!(app.poll(&mut sys));
        assert!(app.poll(&mut sys));
        #[cfg(feature = "system")]
        {
            let saved = frame(&mut app, &mut sys, Key::Char('s'), false, "");
            let path = &app.tabs[0].downloads[0];
            assert!(path.ends_with(".html"));
            assert_eq!(
                saved,
                [Request::Notify(
                    Notice::new("Файл сохранён", path, Status::Success).with_file(path)
                )]
            );
            assert_eq!(
                sys.read_file(path).unwrap(),
                b"<title>T</title><p>Hello</p>"
            );
        }
    }
}

#[cfg(test)]
#[test]
fn desktop_ctrl_w_closes_a_tab_then_the_browser_window() {
    use crate::{
        Desktop, FrameInput, KeyEvent, Modifiers,
        apps::{App, AppKind},
        system::DemoSystem,
    };
    let mut d = Desktop::new(DemoSystem::boxed());
    d.settings.look.animations = false;
    d.open(AppKind::Browser, None);
    let mods = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let press = |d: &mut Desktop, ch| {
        d.frame(&FrameInput {
            width: 1280,
            height: 800,
            scale: 1.,
            time: d.ui.now + 0.5,
            mods,
            keys: vec![KeyEvent {
                key: Key::Char(ch),
                mods,
                down: true,
            }],
            ..Default::default()
        });
    };
    press(&mut d, 't');
    assert!(matches!(&d.windows[0].app,App::Browser(browser) if browser.multiple_tabs()));
    press(&mut d, 'w');
    assert!(!d.windows[0].closing);
    assert!(matches!(&d.windows[0].app,App::Browser(browser) if !browser.multiple_tabs()));
    press(&mut d, 'w');
    assert!(d.windows.iter().all(|w| w.closing));
}
