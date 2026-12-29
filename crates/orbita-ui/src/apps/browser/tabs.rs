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
pub(super) mod links;
pub(super) mod returning;
mod sdk;

const MAX_TABS: usize = 24;
const WARM: usize = 3;
const STRIP_HEIGHT: f32 = 38.;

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
    recent: [Option<u64>; WARM],
    first: usize,
    pub(super) scroll: f32,
    pub(super) closed: Vec<Closed>,
}

impl Tab {
    // A plain-text document has no DOM boxes. Keep its actual content
    // for reflow, but discard the potentially large line index just as
    // for HTML. Never drop a preview player's geometry here.
    fn park_layout(&mut self) {
        match self.source.as_ref().map(|s| &s.kind) {
            Some(super::Media::Html) if !self.document.boxes.is_empty() => {
                self.document.discard_layout();
            }
            Some(super::Media::Text) if !self.layout.fragments.is_empty() => {}
            _ => return,
        }
        self.layout = Default::default();
        self.motion = Default::default();
        if let Some(find) = &mut self.find {
            find.discard_indices();
        }
    }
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
            recent: [Some(0), None, None],
            first: 0,
            scroll: 0.,
            closed: Vec::new(),
        }
    }

    /// The native toolbar keeps the gesture strip free of clickable controls.
    /// SDK views, full-screen video and the tab grid own their existing bounds.
    pub(crate) fn paints_gesture_area(&self, ui: &Ui) -> bool {
        let design = ui.views.browser;
        ui.touch && design.bottom && design.toolbar_glass && self.sdk.is_none() && !self.overview
            && self.tabs.get(self.active).is_some_and(|tab| {
                tab.panel == super::Panel::Page && tab.resources.fullscreen.is_none()
                    && tab.resources.pip.is_none() && !tab.session.camera.active()
            })
    }

    /// Top and bottom colors beneath the phone status and gesture areas.
    /// The caller owns all indicators and contrast in those areas.
    pub fn phone_colors(&self, ui: &Ui) -> (crate::Color, crate::Color) {
        let d = ui.views.browser;
        let t = ui.theme;
        if !self.overview
            && let Some(tab) = self.tabs.get(self.active)
        {
            if tab.resources.fullscreen.is_some() {
                return (crate::Color::BLACK, crate::Color::BLACK);
            }
            return tab.phone_colors(ui);
        }
        (d.surface.color(t).mix(t.amb_blue, 0.13), d.bar.color(t))
    }

    // The overview, moving headers or tab strip can reveal adjacent tabs.
    pub(crate) fn allow_task_preview(&self) -> bool {
        self.sdk.is_none()
            && self.tabs.iter().all(|tab| !tab.private)
            && self.tabs.get(self.active).is_some_and(|tab| {
                !tab.document.tree.nodes.iter().any(|n| {
                    n.tag == "input" && n.get("type").eq_ignore_ascii_case("password")
                })
            })
    }

    /// Reserve debugger chords only while a capable document is stopped.
    pub(crate) fn stepping_calls(&self) -> bool {
        self.tabs.get(self.active)
            .is_some_and(|tab| tab.session.can_step_call(super::script::CallStep::Into))
    }

    pub(crate) fn multiple_tabs(&self) -> bool {
        self.tabs.len() > 1
    }

    /// Pause presentation clocks and revoke mixer ownership when this
    /// window is hidden. No rendering context is needed for this.
    pub(crate) fn freeze_media(&mut self) {
        self.hidden = true;
        self.close_pip();
        for tab in &mut self.tabs {
            tab.visit = None;
            tab.resources.freeze();
            tab.session.camera.revoke();
        }
    }

    /// All pending transfers, including ones in background tabs.
    pub fn transfers(&self) -> impl Iterator<Item = (u64, usize, Option<usize>)> + '_ {
        self.tabs
            .iter()
            .flat_map(|tab| tab.transfer().into_iter().chain(tab.files.active()))
    }

    /// First active transfer, if any, for a compact status display.
    pub fn transfer(&self) -> Option<(u64, usize, Option<usize>)> {
        self.transfers().next()
    }

    #[cfg(feature = "test-v8-pulse")]
    pub(crate) fn service_v8_callback(
        &mut self,
        sys: &mut dyn SystemPort,
        group: u64,
    ) -> bool {
        if self.sdk.is_some() || self.hidden || self.overview {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else { return false };
        if tab.pending.is_some() || tab.retune.is_some() || tab.problem.is_some()
            || !tab.resources.owns_active_group(group)
        {
            return false;
        }
        tab.session.service_v8_callback(sys);
        true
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
            if tab.session.hidden {
                tab.session.camera.revoke();
            }
            tab.session.cold = self.hidden || !self.recent.contains(&Some(tab.slot));
            // This queue belongs to the profile, not the current document.
            // Continue even if its owning tab was parked or navigated away.
            updated |= tab.files.poll(sys);
            let had = tab.pending.is_some();
            // Parked static documents have no wakeup of their own. Once
            // their layout is gone, skip rebuilding the per-request client
            // and ticking an empty resource queue on every desktop frame.
            // Settings, navigation, live media and pending work always win.
            if tab.session.cold
                && tab.session.hidden
                && !had
                && tab.retune.is_none()
                && !tab.session.enabled
                && tab.document.boxes.is_empty()
                && !tab.resources.busy()
                && tab.resources.live_key().is_none()
                && tab
                    .source
                    .as_ref()
                    .is_some_and(|s| s.kind == super::Media::Html)
            {
                continue;
            }
            updated |= tab.poll(sys);
            if tab.session.cold
                && tab.session.hidden
                && (!tab.session.enabled || tab.session.asleep())
                && tab.pending.is_none()
                && !tab.resources.busy()
            {
                tab.park_layout();
            }
            if had && tab.pending.is_none() && index != self.active && !tab.visited.is_empty() {
                tab.visited.clear();
                refresh = true;
            }
        }
        if refresh {
            if let Some(tab) = self.tabs.iter_mut().find(|t| !t.private && t.owns_library) {
                tab.visited = profile::entries(sys, profile::VISITS);
            }
        }
        updated
    }

    /// Only the tab that still owns this ticket can be stopped by a notice.
    pub fn cancel_ticket(&mut self, ticket: u64, sys: &mut dyn SystemPort) -> bool {
        if self
            .tabs
            .iter_mut()
            .any(|tab| tab.files.cancel(ticket, sys))
        {
            return true;
        }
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
            tab.visit = None;
            tab.files.release(sys);
            tab.cancel(sys);
            tab.release_profile(sys);
        }
    }

    fn select(&mut self, index: usize) {
        if index == self.active {
            return;
        }
        self.close_pip();
        let old = &mut self.tabs[self.active];
        old.resources.freeze();
        old.session.camera.revoke();
        old.child = None;
        old.visit = None;
        old.suggestions = Default::default();
        self.active = index;
        let key = Some(self.tabs[index].slot);
        let count = self
            .recent
            .iter()
            .position(|s| *s == key)
            .unwrap_or(WARM - 1);
        self.recent[..=count].rotate_right(1);
        self.recent[0] = key;
        let private = self.tabs[index].private;
        if let Some(from) = self
            .tabs
            .iter()
            .position(|t| t.owns_library && t.private == private)
        {
            if from < index {
                let (a, b) = self.tabs.split_at_mut(index);
                a[from].hand_over_library(&mut b[0]);
            } else if from > index {
                let (a, b) = self.tabs.split_at_mut(from);
                b[0].hand_over_library(&mut a[index]);
            }
        } else {
            self.tabs[index].owns_library = true;
        }
    }

    fn close(&mut self, index: usize, sys: &mut dyn SystemPort) {
        if self.tabs.len() == 1 {
            return;
        }
        self.tabs[index].cancel(sys);
        self.tabs[index].release_profile(sys);
        if self.active == index {
            self.select(if index + 1 < self.tabs.len() {
                index + 1
            } else {
                index - 1
            });
        }
        let mut old = self.tabs.remove(index);
        if let Some(i) = self.recent.iter().position(|s| *s == Some(old.slot)) {
            self.recent[i..].rotate_left(1);
            self.recent[WARM - 1] = None;
        }
        if old.owns_library
            && let Some(sibling) = self.tabs.iter_mut().find(|t| t.private == old.private)
        {
            old.hand_over_library(sibling);
        }
        // hand_over_library moved live jobs to the sibling, if one
        // exists. Dropping the last tab in a profile revokes its tickets.
        old.files.release(sys);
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
        self.add_kind(self.tabs[self.active].private)
    }

    fn add_kind(&mut self, private: bool) -> bool {
        let Some(index) = self.push_tab(private) else {
            return false;
        };
        self.select(index);
        true
    }
    fn push_tab(&mut self, private: bool) -> Option<usize> {
        if self.tabs.len() >= MAX_TABS {
            return None;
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
        tab.private = private;
        if let Some(peer) = self.tabs.iter().find(|t| t.private == private) {
            tab.stores.share_window(&peer.stores);
            tab.extensions = peer.extensions.clone();
            tab.apply_preferences(peer.prefs);
        } else if private {
            tab.apply_preferences(self.tabs[self.active].prefs);
        }
        tab.language = self.tabs[self.active].language;
        tab.device = self.tabs[self.active].device;
        self.tabs.push(tab);
        Some(self.tabs.len() - 1)
    }

    pub(in crate::apps) fn header_width(&self, ui: &Ui, room: f32) -> Option<f32> {
        if self.sdk.is_some() {
            return (!ui.touch && room >= 208.).then(|| 920_f32.min(room - 32.));
        }
        let d = ui.views.browser;
        (d.header && !ui.touch && room >= 254.)
            .then(|| (d.width * self.tabs.len() as f32 + 76.).min(room - 48.))
    }

    /// Extra height of trusted controls. A compact phone toolbar draws its
    /// own material at the navigation edge. Web content never supplies the
    /// title, address or origin indicator background.
    pub(crate) fn toolbar_underlay(
        &self,
        ui: &Ui,
        body: Rect,
        room: f32,
        has_title: bool,
    ) -> Option<f32> {
        let d = ui.views.browser;
        if !d.toolbar_glass {
            return None;
        }
        let active = &self.tabs[self.active];
        if self.sdk.is_some()
            || ui.touch
            || body.w < 430.
            || active.resources.fullscreen.is_some()
            || active.session.camera.active()
        {
            return Some(0.);
        }
        let separate = !has_title || self.header_width(ui, room).is_none();
        let strip = if separate && body.h > 164. {
            STRIP_HEIGHT
        } else {
            0.
        };
        Some(strip + if self.overview { 0. } else { d.height })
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
        self.tabs[self.active].resources.fullscreen = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = !matches!(action, TabAction::New | TabAction::Mode(_));
        cx.ui.keys_taken = true;
        cx.ui.anims.mark_active();
        match action {
            TabAction::Library(panel) => {
                let parent = self.tabs[self.active].slot;
                let private = self.tabs[self.active].private;
                self.tabs[self.active].panel = super::Panel::Page;
                if let Some(i) = self
                    .tabs
                    .iter()
                    .position(|t| t.private == private && t.url() == panel.address())
                {
                    self.select(i);
                    self.tabs[i].read_panel(panel, cx.sys);
                } else if self.add() {
                    let tab = &mut self.tabs[self.active];
                    tab.library_parent = Some(parent);
                    tab.navigate(panel.address(), cx.sys);
                } else {
                    cx.notify(Notice::new(
                        l.text("Вкладки", "Tabs"),
                        l.text(
                            "Закройте одну вкладку для открытия раздела",
                            "Close a tab to open this page",
                        ),
                        Status::Info,
                    ));
                }
            }
            TabAction::Return => {
                let here = self.active;
                let target = self.tabs[here]
                    .library_parent
                    .and_then(|parent| self.tabs.iter().position(|t| t.slot == parent));
                if let Some(i) = target {
                    self.select(i);
                    self.close(here, cx.sys);
                } else {
                    self.tabs[here].library_parent = None;
                    self.tabs[here].navigate(super::location::HOME, cx.sys);
                }
            }
            TabAction::New | TabAction::Mode(_) | TabAction::Restore => {
                if matches!(action, TabAction::Restore)
                    && (self.closed.is_empty() || self.tabs[self.active].private)
                {
                    return;
                }
                let fresh =
                    matches!(action, TabAction::Mode(false)) && self.tabs.iter().all(|t| t.private);
                let success = if let TabAction::Mode(private) = action {
                    self.add_kind(private)
                } else {
                    self.add()
                };
                if !success {
                    cx.notify(Notice::new(
                        l.text("Вкладки", "Tabs"),
                        l.text(
                            "Открыто 24 вкладки. Закройте одну или откройте новое окно.",
                            "24 tabs open. Close a tab or open another window.",
                        ),
                        Status::Info,
                    ));
                    return;
                }
                if fresh {
                    let tab = &mut self.tabs[self.active];
                    tab.apply_preferences(profile::Preferences::read(cx.sys));
                    tab.extensions = super::extensions::Profile::read(cx.sys);
                    tab.visited = profile::entries(cx.sys, profile::VISITS);
                    tab.bookmarks = super::bookmarks(cx.sys);
                    tab.downloads = profile::entries(cx.sys, profile::SAVED);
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
        let extensions = super::extensions::Profile::read(sys);
        if !prefs.record {
            self.closed.clear();
        }
        for tab in &mut self.tabs {
            if tab.private {
                continue;
            }
            tab.apply_preferences(prefs);
            tab.set_extensions(&extensions);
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
            if ui.window_glass {
                let card = r.inset_xy(2., 2.);
                let selected = bg.mix(t.surface_raised, 0.64);
                let alpha = 0.55 * active + (1. - active) * 0.28 * hover;
                ui.p.rect(card, d.tab_radius, Paint::Solid(selected.fade(alpha)));
                ui.p.stroke_rect(card, d.tab_radius, 1., t.stroke_default.fade(active * 0.78));
                ui.p.inset_highlight(card, d.tab_radius, t.glass_highlight.fade(active * 0.61));
            } else {
                ui.p.rect(r, Radii::top(d.tab_radius), Paint::Solid(bg));
            }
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
        self.check_android_visit(cx);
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
            } else {
                // A slow frame can collect both Ctrl down and Ctrl up.
                // Match only the modifiers recorded on this key-down.
                input.keys.iter().find_map(|event| {
                    if !event.down || !event.mods.ctrl || event.mods.alt {
                        None
                    } else {
                        match event.key {
                            Key::Char('n') if event.mods.shift => Some(TabAction::Mode(true)),
                            Key::Char('t') if event.mods.shift => Some(TabAction::Restore),
                            Key::Char('t') => Some(TabAction::New),
                            Key::Char('w') => Some(TabAction::Close(self.active)),
                            Key::Char('a') if event.mods.shift => Some(TabAction::Overview),
                            Key::Char('9') => Some(TabAction::Show(count - 1)),
                            Key::Char(x @ '1'..='8') => {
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
            };
            if let Some(cmd) = which {
                self.action(cx, cmd);
            }
        }
        let tab = &mut self.tabs[self.active];
        if tab.session.camera.active()
            && (self.overview
                || !cx.focused
                || tab.resources.fullscreen.is_some()
                || tab.resources.pip.is_some()
                || tab.panel != super::Panel::Page
                || tab.session.fault.is_some()
                || tab.problem.is_some()
                || !tab.session.enabled
                || tab.session.hidden)
        {
            tab.session.camera.revoke();
        }
        if self.fullscreen_ui(cx, body) {
            return;
        }
        let mut area = body;
        if !header && !cx.ui.touch && body.w >= 200. && body.h > 164. {
            let (strip, rest) = body.split_top(STRIP_HEIGHT);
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
        let tab = &mut self.tabs[index];
        if tab.session.camera.active() {
            let url = &tab.history[tab.current];
            let Some(page) = tab.session.camera.ui(cx, area, url, tab.epoch) else {
                return;
            };
            area = page;
            tab.session.capture_reply(cx, url, tab.epoch);
        }
        let prev = self.tabs[index].prefs;
        let old_styles = self.tabs[index].extensions.clone();
        self.page_with_pip(cx, area);
        if !old_styles.same(&self.tabs[index].extensions) && !self.tabs[index].private {
            let styles = self.tabs[index].extensions.clone();
            if old_styles != styles {
                cx.requests
                    .push(Request::BrowserProfile { forgotten: false });
            }
            for tab in &mut self.tabs {
                tab.set_extensions(&styles);
            }
        }
        let next = self.tabs[index].prefs;
        if prev != next && self.tabs[index].private {
            for tab in self.tabs.iter_mut().filter(|t| t.private) {
                tab.apply_preferences(next);
            }
        } else if prev != next {
            cx.requests
                .push(Request::BrowserProfile { forgotten: false });
            for tab in self.tabs.iter_mut().filter(|t| !t.private) {
                tab.apply_preferences(next);
            }
            if !next.record {
                self.closed.clear();
            }
        }
        if let Some(cmd) = self.tabs[index].outgoing.take() {
            self.tabs[index].child = None;
            self.action(cx, cmd);
        } else {
            self.return_to_android(cx);
            self.follow_child(cx);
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
    fn task_preview_blocks_inactive_private_headers_and_password_forms() {
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        assert!(app.allow_task_preview());
        assert!(app.add_kind(true));
        assert!(!app.allow_task_preview());
        app.select(0);
        assert!(!app.allow_task_preview());
        app.close(1, &mut sys);
        assert!(app.allow_task_preview());
        app.tabs[0].document = super::super::document::Document::html(
            "<form><input type=PASSWORD></form>", true,
        ).unwrap();
        assert!(!app.allow_task_preview());
    }

    #[test]
    fn download_tickets_follow_only_sibling_tabs_in_the_same_profile() {
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0].target("https://example.test/page".into());
        assert!(app.tabs[0].enqueue_file("https://cdn.example/a.zip".into(), &mut sys));
        assert!(app.add());
        assert!(app.tabs[0].files.empty());
        assert_eq!(app.tabs[1].files.active().count(), 1);
        assert!(app.add_kind(true));
        assert!(app.tabs[2].files.empty());
        app.tabs[2].target("https://example.test/page".into());
        assert!(app.tabs[2].enqueue_file("https://cdn.example/b.zip".into(), &mut sys));
        assert_eq!(app.transfers().count(), 2);
        app.close(2, &mut sys);
        assert_eq!(sys.cancelled, [2]);
        assert_eq!(app.transfer(), Some((1, 0, None)));
        assert!(app.cancel_ticket(1, &mut sys));
        assert_eq!(app.transfer(), None);
        assert!(app.tabs[0].problem.is_none());
        assert!(app.tabs[1].problem.is_none());
        assert_eq!(sys.cancelled, [2, 1]);
        assert!(!app.cancel_ticket(1, &mut sys));
        app.cancel(&mut sys);
        assert_eq!(sys.cancelled, [2, 1]);
    }

    #[test]
    fn ordinary_and_private_list_ownership_survives_reorder_close_and_profile_updates() {
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0].bookmarks = vec!["https://normal.test/".into()];
        app.tabs[0].visited = vec!["https://prior.test/".into()];
        assert!(app.add());
        assert!(app.add_kind(true));
        let t = &mut app.tabs[2];
        assert!(t.private && !t.prefs.record && !t.prefs.hints);
        assert!(t.visited.is_empty() && t.bookmarks.is_empty());
        t.target("https://private.test/".into());
        t.bookmarks.push("https://private.test/".into());
        assert!(app.add());
        assert_eq!(app.tabs[3].bookmarks, ["https://private.test/"]);
        app.select(0);
        assert_eq!(app.tabs[0].visited, ["https://prior.test/"]);
        assert_eq!(app.tabs[0].bookmarks, ["https://normal.test/"]);
        app.reorder(2, 1);
        app.close(3, &mut sys);
        assert_eq!(app.tabs[1].bookmarks, ["https://private.test/"]);
        app.select(1);
        app.sync_profile(&mut sys, false);
        assert!(!app.tabs[1].prefs.record);
        app.close(1, &mut sys);
        assert!(app.closed.is_empty());
        assert_eq!(app.tabs[1].bookmarks, ["https://normal.test/"]);
        assert!(app.add_kind(true));
        assert!(app.tabs[2].bookmarks.is_empty());
        assert_eq!(app.tabs.iter().filter(|t| t.owns_library).count(), 2);
    }

    #[test]
    fn dedicated_library_and_private_shortcuts_preserve_the_original_document() {
        let mut sys = system();
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0].target("https://example.test/held".into());
        app.tabs[0]
            .accept(b"<p>Preserved</p>".to_vec(), "text/html")
            .unwrap();
        let mut ui = Ui::new();
        let mut settings = Settings::default();
        let mut press = |app: &mut BrowserApp, key: Key, ctrl: bool, shift: bool| {
            let mods = Modifiers {
                ctrl,
                shift,
                ..Default::default()
            };
            let input = FrameInput {
                width: 930,
                height: 680,
                scale: 1.,
                time: ui.now + 0.2,
                mods,
                keys: vec![KeyEvent {
                    mods,
                    key,
                    down: true,
                }],
                ..Default::default()
            };
            ui.begin(&input);
            let mut requests = Vec::new();
            app.ui(
                &mut AppCx {
                    ui: &mut ui,
                    sys: &mut sys,
                    settings: &mut settings,
                    stats: &Stats::default(),
                    focused: true,
                    wid: 1,
                    requests: &mut requests,
                },
                Rect::new(0., 0., 930., 680.),
            );
            ui.end();
        };
        press(&mut app, Key::Char('h'), true, false);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tabs[1].url(), "orbita:history");
        assert_eq!(app.tabs[0].url(), "https://example.test/held");
        assert!(app.tabs[0].source.is_some());
        press(&mut app, Key::Char(','), true, false);
        assert_eq!(app.tabs[1].url(), "orbita:settings");
        press(&mut app, Key::Escape, false, false);
        assert_eq!(app.tabs.len(), 1);
        assert!(app.tabs[0].source.is_some());
        press(&mut app, Key::Char('n'), true, true);
        assert!(app.tabs[1].private);
        press(&mut app, Key::Char('j'), true, false);
        assert_eq!(app.tabs[1].url(), "orbita:downloads");
        assert!(app.tabs[1].private);
        press(&mut app, Key::Char('w'), true, false);
        assert!(app.closed.is_empty());
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn cold_overview_bounds_retained_text_without_cutting_the_source() {
        extern crate std;
        use super::super::css::Viewport;

        let mut sys = system();
        let mut browser = BrowserApp::new(None, &mut sys);
        let line = "x".repeat(8192);
        let html = alloc::format!("<p>{line}</p>").repeat(6);
        for i in 0..MAX_TABS {
            if i != 0 {
                assert!(browser.add_kind(i % 2 == 1));
            }
            let tab = &mut browser.tabs[i];
            tab.target(alloc::format!("https://example.test/row-{i}"));
            tab.accept(html.as_bytes().to_vec(), "text/html").unwrap();
            tab.address = crate::ui::TextEdit::new("unsent");
            tab.scroll = i as f32 * 12.;
        }
        let bytes = |app: &BrowserApp| {
            app.tabs
                .iter()
                .flat_map(|t| &t.document.spans)
                .map(|s| s.content.capacity())
                .sum::<usize>()
        };
        let before = bytes(&browser);
        browser.poll(&mut sys);
        let after = bytes(&browser);
        assert!(after < before);
        std::println!("COLD_LABELS tabs={MAX_TABS} warm={WARM} before={before} after={after}");
        for (i, tab) in browser.tabs.iter().enumerate() {
            assert_eq!(tab.document.spans.len(), 6);
            assert_eq!(tab.document.overview_lines().count(), 6);
            if i < MAX_TABS - WARM {
                assert!(
                    tab.document
                        .spans
                        .iter()
                        .all(|s| s.content.capacity() <= 192)
                );
            } else {
                assert_eq!(tab.document.spans[0].content, line);
            }
        }
        for i in 0..2 {
            browser.select(i);
            browser.poll(&mut sys);
            let tab = &mut browser.tabs[i];
            assert_eq!(tab.source.as_ref().unwrap().bytes, html.as_bytes());
            assert!(tab.document.prepare(Viewport::default()).unwrap());
            assert!(tab.document.spans.iter().all(|s| s.content == line));
            assert_eq!(tab.document.overview_lines().next().unwrap().0.len(), 192);
            assert_eq!(tab.address.text, "unsent");
            assert_eq!(tab.scroll, i as f32 * 12.);
            assert_eq!(tab.private, i == 1);
        }
        assert_eq!(sys.ticket, 0);
    }

    #[test]
    fn cold_plain_text_lets_go_of_wrapping_but_keeps_reader_state() {
        use super::super::Find;
        use crate::gfx::text::Fonts;

        let mut sys = system();
        let mut browser = BrowserApp::new(None, &mut sys);
        let mut fonts = Fonts::new();
        let tab = &mut browser.tabs[0];
        let body = "Текст\r\n".repeat(256);
        tab.target("https://example.test/notes.txt".into());
        tab.accept(body.as_bytes().to_vec(), "text/plain; charset=utf-8")
            .unwrap();
        tab.layout
            .reflow(&tab.document, &mut fonts, 390., 100)
            .unwrap();
        let count = tab.layout.fragments.len();
        assert_eq!(count, 256);
        let height = tab.layout.height;
        tab.scroll = 240.;
        let mut find = Find::default();
        find.edit.text = "Текст".into();
        find.query = find.edit.text.clone();
        find.matches = (0..count).collect();
        find.selected = 20;
        tab.find = Some(find);

        for _ in 1..WARM {
            assert!(browser.add());
        }
        browser.poll(&mut sys);
        assert_eq!(browser.tabs[0].layout.fragments.len(), count);
        assert!(browser.add());
        browser.poll(&mut sys);
        assert_eq!(browser.tabs[0].layout.fragments.capacity(), 0);
        assert!(!browser.poll(&mut sys));
        browser.select(0);
        browser.poll(&mut sys);

        let tab = &mut browser.tabs[0];
        assert_eq!(tab.scroll, 240.);
        assert_eq!(tab.source.as_ref().unwrap().bytes, body.as_bytes());
        assert_eq!(tab.document.spans[0].content, body.replace('\r', ""));
        let find = tab.find.as_ref().unwrap();
        assert_eq!(find.edit.text, "Текст");
        assert!(find.restoring);
        assert_eq!(find.selected, 20);
        assert_eq!(find.matches.capacity(), 0);
        tab.layout
            .reflow(&tab.document, &mut fonts, 390., 100)
            .unwrap();
        assert_eq!(tab.layout.fragments.len(), count);
        assert_eq!(tab.layout.height, height);
        assert_eq!(sys.ticket, 0);
    }

    #[test]
    fn cold_tabs_trim_compiled_css_and_keep_distinct_form_drafts() {
        extern crate std;
        use super::super::{css::Viewport, script::DefaultAction};

        let mut sys = system();
        let mut browser = BrowserApp::new(None, &mut sys);
        let html = alloc::format!(
            "<style>{}
             :root {{ --accent: #123456 }}
             main > p.note {{ color: var(--accent) }}
             @media (max-width: 600px) {{ .note {{ font-size: 24px }} }}
             </style><main><p class=note>Note</p>
             <form action='/save'><input name=msg required></form></main>",
            ".unused { color: blue; padding: 1px; }".repeat(1000)
        );
        for (i, draft) in ["first draft", "private draft"].iter().enumerate() {
            if i != 0 {
                assert!(browser.add_kind(true));
            }
            let tab = &mut browser.tabs[i];
            tab.target("https://example.test/editor".into());
            tab.accept(html.as_bytes().to_vec(), "text/html").unwrap();
            let tree = &tab.document.tree;
            let key = tree.nodes.iter().find(|n| n.tag == "input").unwrap().key;
            tab.forms.write(tree, key, draft, false);
        }
        let before = browser.tabs[0].document.sheet.spare_bytes();
        assert!(before > 0);
        for _ in 0..WARM - 1 {
            assert!(browser.add());
        }
        browser.poll(&mut sys);
        assert_eq!(browser.tabs[0].document.sheet.spare_bytes(), 0);
        assert_eq!(browser.tabs[1].document.sheet.spare_bytes(), before);
        assert!(browser.add());
        browser.poll(&mut sys);
        assert_eq!(browser.tabs[1].document.sheet.spare_bytes(), 0);
        std::println!("COLD_CSS spare_bytes_released_per_tab={before}");

        for (i, draft) in ["first+draft", "private+draft"].iter().enumerate() {
            browser.select(i);
            browser.poll(&mut sys);
            let tab = &mut browser.tabs[i];
            assert_eq!(tab.private, i == 1);
            assert_eq!(tab.history, ["orbita:home", "https://example.test/editor"]);
            assert!(tab.document.boxes.is_empty());
            tab.document
                .prepare(Viewport {
                    width: 390.,
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(tab.document.sheet.spare_bytes(), 0);
            let note = tab
                .document
                .spans
                .iter()
                .find(|s| s.content == "Note")
                .unwrap();
            assert_eq!(note.style.color, Some(crate::Color::rgb_hex(0x123456)));
            assert_eq!(note.style.text.size, 24.);
            let nodes = &tab.document.tree.nodes;
            let form = nodes.iter().find(|n| n.tag == "form").unwrap().key;
            // Inspect only the encoded target of an explicit submit.
            // The fake port refuses resource requests without starting them.
            assert!(tab.default_action(DefaultAction::Submit { form, submitter: 0 }, &mut sys));
            assert_eq!(
                tab.url(),
                alloc::format!("https://example.test/save?msg={draft}")
            );
        }
        assert_eq!(sys.ticket, 0);
    }

    #[test]
    fn cold_static_tabs_release_spare_dom_slots_and_restore_without_network() {
        extern crate std;
        use super::super::{css, dom};
        use core::mem::size_of;

        // A reproducible lower bound on the retained allocation. Do not
        // count string payloads, allocator metadata or process-wide RSS.
        fn slots(tab: &Tab) -> usize {
            let nodes = &tab.document.tree.nodes;
            let attrs = nodes.iter().map(|n| n.attrs.capacity()).sum::<usize>();
            nodes.capacity() * size_of::<dom::Node>()
                + attrs * size_of::<(alloc::string::String, alloc::string::String)>()
        }

        let mut sys = system();
        let mut browser = BrowserApp::new(None, &mut sys);
        let body = "<article class='entry'><a href='/next'>Next</a></article>".repeat(100);
        for i in 0..MAX_TABS {
            if i != 0 {
                assert!(browser.add());
            }
            let tab = &mut browser.tabs[i];
            tab.target(alloc::format!("https://example.test/page-{i}"));
            tab.accept(body.as_bytes().to_vec(), "text/html").unwrap();
            tab.scroll = i as f32 * 19.;
        }
        let before = browser.tabs.iter().map(slots).sum::<usize>();
        browser.poll(&mut sys);
        let after = browser.tabs.iter().map(slots).sum::<usize>();
        std::println!("COLD_DOM tabs={MAX_TABS} warm={WARM} before={before} after={after}");
        assert!(after < before);
        for (i, tab) in browser.tabs.iter().enumerate() {
            assert_eq!(tab.document.boxes.is_empty(), i < MAX_TABS - WARM);
        }
        for _ in 0..10 {
            assert!(!browser.poll(&mut sys));
        }

        // A global stylesheet setting must wake even the oldest tab.
        let old = &mut browser.tabs[0];
        let mut prefs = old.prefs;
        prefs.css = false;
        old.apply_preferences(prefs);
        assert!(browser.poll(&mut sys));
        assert!(browser.tabs[0].retune.is_none());
        for i in 0..MAX_TABS {
            browser.select(i);
            browser.poll(&mut sys);
            let tab = &mut browser.tabs[i];
            tab.document.prepare(css::Viewport::default()).unwrap();
            assert_eq!(tab.document.links.len(), 100);
            assert_eq!(tab.document.links[99], "/next");
            assert_eq!(tab.scroll, i as f32 * 19.);
            assert_eq!(tab.url(), alloc::format!("https://example.test/page-{i}"));
        }
        assert_eq!(sys.ticket, 0);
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
        keyboard_sequence(false);
    }

    #[test]
    fn fast_tab_chords_survive_control_and_shift_released_in_the_same_frame() {
        keyboard_sequence(true);
    }

    fn keyboard_sequence(released: bool) {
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
                    mods: if released { Modifiers::default() } else { mods },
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
