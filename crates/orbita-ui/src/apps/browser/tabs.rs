//! Each tab owns a navigation stack and may load independently. Shared
//! library lists move to the active reader when switching tabs.
use super::{Tab, TabAction, history::Closed, profile};
use crate::{
    anim::Ease,
    apps::{AppCx, Request},
    geom::{Radii, Rect},
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    system::SystemPort,
    tokens::{motion, text},
    ui::{CursorKind, Ui, id2},
};
use alloc::{vec, vec::Vec};

mod gesture;
mod sdk;

const MAX_TABS: usize = 8;

/// One browser window. Each tab retains a bounded source, history, viewport
/// and find state. Background transfers are advanced by the desktop.
pub struct BrowserApp {
    sdk: Option<alloc::boxed::Box<crate::apps::sdk_browser::BrowserApp>>,
    pub(super) tabs: Vec<Tab>,
    pub(super) active: usize,
    in_header: bool,
    overview: bool,
    hidden: bool,
    pub(super) drag: gesture::Gesture,
    next_slot: u64,
    first: usize,
    pub(super) scroll: f32,
    pub(super) closed: Vec<Closed>,
}

impl BrowserApp {
    /// Open the home page, a literal file path or an HTTP URL.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self::with_tab(Tab::new(arg, sys))
    }

    /// Launch with trusted device preferences before the first HTTP request.
    pub(crate) fn launch(
        arg: Option<&str>,
        sys: &mut dyn SystemPort,
        settings: &crate::shell::Settings,
        phone: bool,
    ) -> Self {
        let device = super::client::Device::read(settings, phone);
        Self::with_tab(Tab::launch(arg, sys, settings.language, device))
    }

    fn with_tab(tab: Tab) -> Self {
        Self {
            sdk: None,
            tabs: vec![tab],
            active: 0,
            in_header: false,
            overview: false,
            hidden: false,
            drag: Default::default(),
            next_slot: 1,
            first: 0,
            scroll: 0.,
            closed: Vec::new(),
        }
    }

    /// Top and bottom colors beneath the phone status and gesture areas.
    /// The caller owns all indicators and contrast in those areas.
    pub fn phone_colors(&self, ui: &Ui) -> (crate::Color, crate::Color) {
        let d = ui.views.browser;
        let t = ui.theme;
        if !self.overview
            && let Some(tab) = self.tabs.get(self.active)
        {
            return tab.phone_colors(ui);
        }
        (d.surface.color(t).mix(t.amb_blue, 0.13), d.bar.color(t))
    }

    pub(crate) fn multiple_tabs(&self) -> bool {
        self.tabs.len() > 1
    }

    /// Pause presentation clocks and revoke mixer ownership when this
    /// window is hidden. No rendering context is needed for this.
    pub(crate) fn freeze_media(&mut self) {
        self.hidden = true;
        for tab in &mut self.tabs {
            tab.resources.freeze();
        }
    }

    /// All pending transfers, including ones in background tabs.
    pub fn transfers(&self) -> impl Iterator<Item = (u64, usize, Option<usize>)> + '_ {
        self.tabs.iter().filter_map(Tab::transfer)
    }

    /// First active transfer, if any, for a compact status display.
    pub fn transfer(&self) -> Option<(u64, usize, Option<usize>)> {
        self.transfers().next()
    }

    /// Collect each independent transfer once. Do not short-circuit on the
    /// first active tab, which could otherwise starve all later requests.
    pub fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        if self.sdk.is_some() {
            return false;
        }
        let mut updated = false;
        let mut refresh = false;
        // Give an incoming gesture or render-blocking script the first
        // available worker, before background downloads can occupy it.
        for step in 0..self.tabs.len() {
            let index = (self.active + step) % self.tabs.len();
            let tab = &mut self.tabs[index];
            tab.session.hidden = self.hidden || self.overview || index != self.active;
            let had = tab.pending.is_some();
            updated |= tab.poll(sys);
            if had && tab.pending.is_none() && index != self.active && !tab.visited.is_empty() {
                tab.visited.clear();
                refresh = true;
            }
        }
        if refresh {
            self.tabs[self.active].visited = profile::entries(sys, profile::VISITS);
        }
        updated
    }

    /// Only the tab that still owns this ticket can be stopped by a notice.
    pub fn cancel_ticket(&mut self, ticket: u64, sys: &mut dyn SystemPort) -> bool {
        if let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.pending.as_ref().is_some_and(|p| p.ticket == ticket))
        {
            tab.cancel(sys);
            return true;
        }
        false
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
        old.resources.freeze();
        old.suggestions = Default::default();
        let (visits, downloads, bookmarks) = (
            core::mem::take(&mut old.visited),
            core::mem::take(&mut old.downloads),
            core::mem::take(&mut old.bookmarks),
        );
        let prefs = old.prefs;
        self.active = index;
        let new = &mut self.tabs[index];
        new.visited = visits;
        new.downloads = downloads;
        new.bookmarks = bookmarks;
        new.apply_preferences(prefs);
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
        let mut old = self.tabs.remove(index);
        if let Some(entry) = old.close_history() {
            if self.closed.len() >= MAX_TABS {
                self.closed.remove(0);
            }
            self.closed.push(entry);
        }
        if self.active > index {
            self.active -= 1;
        }
    }

    fn add(&mut self) -> bool {
        if self.tabs.len() >= MAX_TABS {
            return false;
        }
        // Distinct IDs prevent an old field, double click, animation or
        // scroll target from attaching to a newly opened page.
        let slot = loop {
            let next = self.next_slot;
            self.next_slot = (self.next_slot + 1) & ((1 << 55) - 1);
            if self.tabs.iter().all(|tab| tab.slot != next) {
                break next;
            }
        };
        let mut tab = Tab::blank(slot);
        tab.stores.share_window(&self.tabs[self.active].stores);
        tab.language = self.tabs[self.active].language;
        tab.device = self.tabs[self.active].device;
        self.tabs.push(tab);
        self.select(self.tabs.len() - 1);
        true
    }

    pub(in crate::apps) fn header_width(&self, ui: &Ui, room: f32) -> Option<f32> {
        if self.sdk.is_some() {
            return (!ui.touch && room >= 208.).then(|| 920_f32.min(room - 32.));
        }
        let d = ui.views.browser;
        (d.header && !ui.touch && room >= 254.)
            .then(|| (d.width * self.tabs.len() as f32 + 76.).min(room - 48.))
    }

    pub(in crate::apps) fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        self.in_header = true;
        if let Some(app) = self.sdk.as_deref_mut() {
            app.title_bar(cx, area);
            return;
        }
        self.strip(cx, area);
    }

    pub(super) fn action(&mut self, cx: &mut AppCx, action: TabAction) {
        let l = cx.settings.language;
        self.drag = Default::default();
        cx.ui.focus = None;
        cx.ui.hide_keyboard = !matches!(action, TabAction::New);
        cx.ui.keys_taken = true;
        cx.ui.anims.mark_active();
        match action {
            TabAction::New | TabAction::Restore => {
                if matches!(action, TabAction::Restore) && self.closed.is_empty() {
                    return;
                }
                if !self.add() {
                    cx.notify(Notice::new(
                        l.text("Вкладки", "Tabs"),
                        l.text(
                            "Открыто восемь вкладок. Закройте одну или откройте новое окно.",
                            "Eight tabs open. Close a tab or open another window.",
                        ),
                        Status::Info,
                    ));
                    return;
                }
                self.overview = false;
                if matches!(action, TabAction::Restore)
                    && let Some(entry) = self.closed.pop()
                {
                    self.tabs[self.active].reopen(entry, cx.sys);
                } else {
                    cx.ui.focus = Some(id2(cx.id("browser"), 1));
                    cx.ui.show_keyboard |= cx.ui.touch;
                }
            }
            TabAction::Show(index) if index < self.tabs.len() => {
                self.select(index);
                self.overview = false;
            }
            TabAction::Close(index) if index < self.tabs.len() => {
                if self.tabs.len() == 1 {
                    cx.requests.push(Request::CloseSelf);
                    return;
                }
                self.close(index, cx.sys);
            }
            TabAction::Overview => {
                self.overview = !self.overview;
                let key = id2(cx.id("browser-grid"), 0x340);
                let duration = cx.ui.views.browser.overview_motion;
                if cx.ui.look.animations && duration > 0. && self.overview {
                    cx.ui
                        .anims
                        .start(key, 0., 1., duration, Ease::Out, cx.ui.now);
                } else {
                    cx.ui.anims.remove(key);
                }
            }
            TabAction::Forget => {
                self.forget_history();
                cx.requests
                    .push(Request::BrowserProfile { forgotten: true });
            }
            _ => {}
        }
    }

    fn forget_history(&mut self) {
        self.closed.clear();
        for tab in &mut self.tabs {
            tab.visited.clear();
            tab.history = vec![tab.url().into()];
            tab.current = 0;
            tab.stores.clear();
            tab.routes = Default::default();
            tab.routes.reset(0, false);
            tab.confirm_clear = false;
        }
    }

    pub(crate) fn sync_profile(&mut self, sys: &mut dyn SystemPort, forgotten: bool) {
        if self.sdk.is_some() {
            return;
        }
        if forgotten {
            self.forget_history();
        }
        let prefs = profile::Preferences::read(sys);
        if !prefs.record {
            self.closed.clear();
        }
        for tab in &mut self.tabs {
            tab.apply_preferences(prefs);
        }
    }

    fn reorder(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let slot = self.tabs[self.active].slot;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|t| t.slot == slot).unwrap_or(to);
    }

    fn strip(&mut self, cx: &mut AppCx, strip: Rect) {
        let l = cx.settings.language;
        let scope = cx.id("browser-tabs");
        let ui = &mut *cx.ui;
        let d = ui.views.browser;
        let t = ui.theme;
        let count = self.tabs.len();
        let show_overview = count > 1 || strip.w > 190.;
        let buttons = if show_overview { 74. } else { 38. };
        let width = (strip.w - buttons).max(65.);
        let visible = ((width / 112.) as usize).clamp(1, count);
        self.first = self
            .first
            .min(count - visible)
            .min(self.active)
            .max((self.active + 1).saturating_sub(visible));
        let step = (width / visible as f32).min(d.width);
        let mut action = None;
        let mut relocate = None;
        for (index, tab) in self.tabs.iter().enumerate().skip(self.first).take(visible) {
            let id = id2(scope, tab.slot + 100);
            let left = ui.anim(
                id2(id, 7),
                (index - self.first) as f32 * step,
                motion::FAST,
                Ease::Out,
            );
            let r = Rect::new(strip.x + left, strip.y, step - 2., strip.h);
            let (label, close) = r.split_right(32.);
            let selected = self.active == index && !self.overview;
            let hit = ui.interact(id, label);
            let hover = ui.hover_t(id, ui.hovering(r));
            let active = ui.anim(
                id2(id, 1),
                if selected { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let bg = d
                .surface
                .color(t)
                .mix(t.ink, 0.055 * hover)
                .mix(d.bar.color(t), active);
            ui.p.rect(r, Radii::top(d.tab_radius), Paint::Solid(bg));
            if index > self.first && !selected && index != self.active + 1 {
                ui.p.rect(
                    Rect::new(r.x - 1., r.y + 8., 1., r.h - 16.),
                    0.,
                    Paint::Solid(t.stroke_default),
                );
            }
            let name = tab.caption(l);
            let (start, label) = label.split_left(36.);
            let symbol = start.center_box(17., 17.);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.show_tooltip(name, r);
            }
            tab.symbol(ui, symbol);
            let caption = ui.p.ellipsize(&text::LABEL_13, name, label.w);
            ui.p.text_in(
                label,
                &text::LABEL_13,
                &caption,
                t.ink_muted.mix(t.ink, active.max(hover)),
                0.,
            );
            let dragging = self.drag.track(ui, id, hit.pressed, step);
            if dragging.commit && count > 1 {
                let to = self.first + (((ui.mouse.x - strip.x) / step) as usize).min(visible - 1);
                relocate = Some((index, to));
            } else if dragging.block_click {
                if hit.down {
                    let to = (((ui.mouse.x - strip.x) / step) as usize).min(visible - 1);
                    let insert = to + usize::from(self.first + to > index);
                    ui.p.rect(
                        Rect::new(
                            strip.x + insert as f32 * step - 1.,
                            strip.y + 4.,
                            2.,
                            strip.h - 8.,
                        ),
                        1.,
                        Paint::Solid(t.accent),
                    );
                }
            } else if hit.clicked {
                action = Some(TabAction::Show(index));
            }
            let h = ui.icon_button(id2(id, 2), close.center_box(24., 24.), Icon::IClose, false);
            if h.hovered {
                ui.show_tooltip(
                    l.text("Закрыть вкладку  Ctrl W", "Close tab  Ctrl W"),
                    close,
                );
            }
            if h.clicked {
                action = Some(TabAction::Close(index));
            }
        }
        let x = strip.x + visible as f32 * step + 3.;
        for (i, icon, tip, cmd) in [
            (
                0,
                Icon::IPlus,
                l.text("Новая вкладка  Ctrl T", "New tab  Ctrl T"),
                TabAction::New,
            ),
            (
                1,
                Icon::IChevD,
                l.text("Все вкладки", "All tabs"),
                TabAction::Overview,
            ),
        ] {
            if i == 1 && !show_overview {
                continue;
            }
            let rect = Rect::new(x + i as f32 * 35., strip.y, 34., strip.h).center_box(31., 31.);
            let hit = ui.icon_button(id2(scope, i), rect, icon, false);
            if hit.hovered {
                ui.show_tooltip(tip, rect);
            }
            if hit.clicked {
                action = Some(cmd);
            }
        }
        if let Some((from, to)) = relocate {
            self.reorder(from, to);
            ui.anims.mark_active();
        } else if let Some(cmd) = action {
            self.action(cx, cmd);
        }
    }

    /// Paint only the selected page. All hardware shortcuts work on phone too.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        self.hidden = false;
        let device = super::client::Device::read(cx.settings, cx.ui.touch);
        for tab in &mut self.tabs {
            tab.device = device;
            if tab.url() != super::location::HELP {
                tab.language = cx.settings.language;
            }
        }
        let header = core::mem::take(&mut self.in_header);
        if let Some(app) = self.sdk.as_deref_mut() {
            // On phones there is no desktop title bar. Retain the entire
            // SDK engine selector and address field in the app viewport.
            let pane = if header {
                body
            } else {
                let (bar, rest) = body.split_top(cx.ui.views.browser.height.min(body.h));
                app.title_bar(cx, bar);
                rest
            };
            app.ui(cx, pane);
            return;
        }
        let count = self.tabs.len();
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            let input = &cx.ui.input;
            let which = if self.overview && input.pressed(Key::Escape) {
                Some(TabAction::Overview)
            } else if input.mods.ctrl && !input.mods.alt {
                input.keys.iter().find_map(|event| {
                    if !event.down {
                        None
                    } else {
                        match event.key {
                            Key::Char('t') if event.mods.shift => Some(TabAction::Restore),
                            Key::Char('t') => Some(TabAction::New),
                            Key::Char('w') => Some(TabAction::Close(self.active)),
                            Key::Char('a') if event.mods.shift => Some(TabAction::Overview),
                            Key::Char(x @ '1'..='9') => {
                                Some(TabAction::Show((x as usize - '1' as usize).min(count - 1)))
                            }
                            Key::Tab if count > 1 => Some(TabAction::Show(
                                (self.active + if event.mods.shift { count - 1 } else { 1 })
                                    % count,
                            )),
                            _ => None,
                        }
                    }
                })
            } else {
                None
            };
            if let Some(cmd) = which {
                self.action(cx, cmd);
            }
        }
        let mut area = body;
        if !header && !cx.ui.touch && body.w >= 200. && body.h > 164. {
            let (strip, rest) = body.split_top(38.);
            self.strip(cx, strip.inset_xy(9., 0.));
            area = rest;
        }
        if self.overview {
            self.tabs[self.active].resources.freeze();
            self.tabs[self.active].suggestions = Default::default();
            self.grid(cx, area);
            return;
        }
        let index = self.active;
        let prev = self.tabs[index].prefs;
        self.tabs[index].ui(cx, area);
        let next = self.tabs[index].prefs;
        if prev != next {
            cx.requests
                .push(Request::BrowserProfile { forgotten: false });
            for tab in &mut self.tabs {
                tab.apply_preferences(next);
            }
            if !next.record {
                self.closed.clear();
            }
        }
        if let Some(cmd) = self.tabs[index].outgoing.take() {
            self.action(cx, cmd);
        }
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
        for _ in 4..MAX_TABS {
            assert!(browser.add());
        }
        assert!(!browser.add());
        assert_eq!(browser.tabs.len(), MAX_TABS);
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
    fn reopening_restores_only_public_addresses_and_zoom_adjusted_positions() {
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        assert!(app.add());
        let tab = &mut app.tabs[1];
        tab.prefs.record = false;
        tab.target("https://example.test/private".into());
        tab.prefs.record = true;
        tab.target("https://example.test/first".into());
        tab.accept(b"<p>Hello</p>".to_vec(), "text/html").unwrap();
        tab.scroll = 320.;
        tab.prefs.zoom = 100;
        tab.target("https://docs.example/guide/index.html".into());
        tab.accept(b"<p>Second</p>".to_vec(), "text/html").unwrap();
        tab.scroll = 740.;
        tab.target("https://example.test/third".into());
        tab.scroll = 1.;
        tab.move_history(tab.current - 1, &mut sys);
        assert!(tab.poll(&mut sys));
        assert!(tab.poll(&mut sys));
        tab.anchor_scroll();
        assert_eq!(tab.scroll, 740.);
        app.close(1, &mut sys);
        assert_eq!(app.closed.len(), 1);
        assert!(app.add());
        let tab = &mut app.tabs[1];
        tab.prefs.zoom = 125;
        tab.reopen(app.closed.pop().unwrap(), &mut sys);
        assert_eq!(
            tab.history,
            [
                "https://example.test/first",
                "https://docs.example/guide/index.html",
                "https://example.test/third",
            ]
        );
        assert_eq!(tab.current, 1);
        assert_eq!(sys.ticket, 2);
        assert!(tab.poll(&mut sys));
        assert!(tab.poll(&mut sys));
        tab.anchor_scroll();
        assert_eq!(tab.scroll, 925.);
        tab.move_history(0, &mut sys);
        assert_eq!(tab.url(), "https://example.test/first");
        assert_eq!(sys.ticket, 3);
        tab.anchor_scroll();
        assert_eq!(tab.scroll, 400.);
        app.forget_history();
        assert!(app.closed.is_empty());
        assert_eq!(app.tabs[1].current, 0);
        assert_eq!(app.tabs[1].history.len(), 1);
        app.cancel(&mut sys);
    }

    #[test]
    fn overview_swipe_can_be_canceled_and_restored_while_vertical_pans_only_scroll() {
        use crate::{geom::Vec2, input::MouseButtons};
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0].target("https://example.test/first".into());
        for _ in 0..7 {
            assert!(app.add());
        }
        app.overview = true;
        let mut ui = Ui::new();
        ui.touch = true;
        let mut touch = |app: &mut BrowserApp, x: f32, y: f32, down: bool| {
            ui.begin(&FrameInput {
                width: 390,
                height: 750,
                time: ui.now + 0.25,
                scale: 1.,
                mouse: Some(Vec2::new(x, y)),
                buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
            app.ui(
                &mut AppCx {
                    ui: &mut ui,
                    sys: &mut sys,
                    settings: &mut Settings::default(),
                    stats: &Stats::default(),
                    requests: &mut Vec::new(),
                    focused: true,
                    wid: 1,
                },
                Rect::new(0., 0., 390., 750.),
            );
            ui.end();
        };
        touch(&mut app, 100., 145., true);
        touch(&mut app, 70., 146., true);
        touch(&mut app, 70., 146., false);
        assert!(app.overview);
        assert_eq!(app.tabs.len(), 8);
        touch(&mut app, 138., 145., true);
        touch(&mut app, 35., 146., true);
        touch(&mut app, 35., 146., false);
        assert!(app.overview);
        assert_eq!(app.tabs.len(), 7);
        assert_eq!(app.closed.len(), 1);
        touch(&mut app, 102., 216., true);
        touch(&mut app, 104., 112., true);
        touch(&mut app, 106., 72., false);
        assert!(app.overview && app.scroll > 100.);
        assert_eq!(app.tabs.len(), 7);
        touch(&mut app, 75., 724., true);
        touch(&mut app, 75., 724., false);
        assert_eq!(app.tabs.len(), 8);
        assert!(app.closed.is_empty());
        assert_eq!(app.tabs[app.active].url(), "https://example.test/first");
        assert_eq!(app.tabs[app.active].slot, 8);
        app.cancel(&mut sys);
    }

    #[test]
    fn dragging_a_tab_preserves_ownership_and_keeps_the_active_page() {
        let mut sys = system();
        let mut app = BrowserApp::new(Some("http://10.0.2.2/"), &mut sys);
        assert!(app.add());
        assert!(app.add());
        app.tabs[2].address = crate::ui::TextEdit::new("unfinished");
        app.reorder(2, 0);
        assert_eq!(app.active, 0);
        assert_eq!(app.tabs[0].address.text, "unfinished");
        assert_eq!(app.tabs[1].transfer(), Some((1, 0, None)));
        app.reorder(1, 0);
        assert_eq!(app.active, 1);
        assert_eq!(app.tabs[1].address.text, "unfinished");
        app.close(0, &mut sys);
        assert_eq!(app.active, 0);
        assert_eq!(sys.cancelled, [1]);
        assert_eq!(app.tabs[0].address.text, "unfinished");
    }

    #[test]
    fn cancelling_a_background_notice_preserves_the_other_page() {
        let mut sys = system();
        let mut app = BrowserApp::new(Some("http://10.0.2.2/first"), &mut sys);
        assert!(app.add());
        app.tabs[1].navigate("http://10.0.2.2/second", &mut sys);
        assert!(app.cancel_ticket(1, &mut sys));
        assert!(!app.cancel_ticket(1, &mut sys));
        assert!(!app.cancel_ticket(99, &mut sys));
        assert_eq!(app.active, 1);
        assert_eq!(app.transfer(), Some((2, 0, None)));
        assert!(app.poll(&mut sys));
        assert_eq!(app.transfer(), Some((2, 5, None)));
        assert!(app.poll(&mut sys));
        assert!(!app.poll(&mut sys));
        assert_eq!(sys.cancelled, [1]);
        assert_eq!(app.tabs[0].problem, Some(Problem::Cancelled));
        assert_eq!(app.tabs[1].document.title, "T");
    }

    #[test]
    fn keyboard_new_switch_close_cancels_one_of_two_transfers() {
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
        assert_eq!(app.tabs[1].problem, None);
        assert_eq!(app.transfers().map(|t| t.0).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(sys.ticket, 2);
        frame(&mut app, &mut sys, Key::Tab, true, "");
        assert_eq!(app.active, 0);
        frame(&mut app, &mut sys, Key::Tab, false, "");
        assert_eq!(app.active, 1);
        frame(&mut app, &mut sys, Key::Char('w'), false, "");
        assert!(!app.multiple_tabs());
        assert_eq!(sys.cancelled, [2]);
        assert_eq!(app.active, 0);
        frame(&mut app, &mut sys, Key::Char('t'), true, "");
        assert_eq!(app.tabs[1].url(), "http://10.0.2.2/other");
        assert_eq!(app.active, 1);
        assert!(app.closed.is_empty());
        frame(&mut app, &mut sys, Key::Char('1'), false, "");
        assert_eq!(app.active, 0);
        frame(&mut app, &mut sys, Key::Char('a'), true, "");
        assert!(app.overview);
        frame(&mut app, &mut sys, Key::Char('2'), false, "");
        assert!(!app.overview);
        assert_eq!(app.active, 1);
        frame(&mut app, &mut sys, Key::Char('w'), false, "");
        assert_eq!(sys.cancelled, [2, 3]);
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
