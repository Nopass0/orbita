//! The inspector is native chrome. It sees one tab and never dispatches
//! input into the page below its controls. Commands use the same sandbox as
//! the inspected page. Its contents are discarded with the document.
mod elements;
pub(super) mod grid;
mod journal;
mod network;
mod panels;
mod sources;
mod storage;
#[cfg(test)]
mod toolbar_tests;
mod timeline;
mod transfers;
use super::{Panel, Tab, document::Kind, forms::Forms, location};
use crate::{
    Color,
    anim::Ease,
    apps::AppCx,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::{CursorKind, TextEdit, Ui, id2},
};
use alloc::{boxed::Box, format, string::String, vec::Vec};
pub(super) use network::{Network, Reply};
use orbita_abi::appearance::Language;

const ELEMENTS: usize = 0;
const STYLES: usize = 1;
const CONSOLE: usize = 2;
const NETWORK: usize = 3;
const METRICS: usize = 4;
const SOURCES: usize = 5;
const STORAGE: usize = 6;

pub(super) fn label(raw: &str, max: usize) -> String {
    raw.chars().take(max).map(|c|if c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){' '}else{c}).collect()
}

#[derive(Default)]
pub(super) struct Inspector {
    panel: usize,
    picked: Option<u32>,
    pick: bool,
    reveal: bool,
    enter: bool,
    scroll: [f32; 6],
    sources: sources::Sources,
    storage: storage::Storage,
    edit: TextEdit,
    history: Vec<String>,
    recall: Option<usize>,
    folded: Vec<u32>,
    dom: Vec<(usize, usize)>,
    signature: Option<(u32, usize)>,
    styles: Vec<(String, String)>,
    style_key: Option<(u32, u32)>,
    style_box: Option<usize>,
    grid: grid::Overlay,
    logs: [journal::Journal; 2],
    export: Option<usize>,
    copy: bool,
    size: [f32; 2],
    previous: Vec2,
    dock: Option<bool>,
    opening: f64,
}

fn command(scope: u64) -> u64 {
    id2(scope, 0xa1)
}
fn tool(scope: u64, slot: u64) -> u64 {
    id2(id2(scope, 0x5acc), slot)
}
fn captions(l: Language) -> [(&'static str, Icon); 7] {
    [
        (l.text("Элементы", "Elements"), Icon::ICode),
        (l.text("Стили", "Styles"), Icon::IPalette),
        (l.text("Консоль", "Console"), Icon::ITerminal),
        (l.text("Сеть", "Network"), Icon::IGlobe),
        (l.text("Нагрузка", "Performance"), Icon::ISpeed),
        (l.text("Исходники", "Sources"), Icon::IFile),
        (l.text("Данные", "Storage"), Icon::IDrive),
    ]
}

/// Keep each tool recognisable as the panel is docked and resized. Short
/// translated names must not hide their glyphs on just a handful of tabs.
fn tab_face(ui: &mut Ui, area: Rect, glyph: Icon, name: &str, ink: Color, labels: bool) {
    let edge = if ui.touch { 19.0_f32 } else { 17.0_f32 }.min(area.w.max(0.));
    let icon = if labels {
        let text_width = ui.p.measure(&text::LABEL_SM, name);
        let group = area.center_box(edge + 6. + text_width, area.h);
        let (icon, label) = group.split_left(edge);
        ui.p.text_in(label.split_left(6.).1, &text::LABEL_SM, name, ink, 0.5);
        icon.center_box(edge, edge)
    } else {
        area.center_box(edge, edge)
    };
    ui.icon(glyph, icon, ink);
}

impl Tab {
    pub(super) fn restart_debugger(&mut self, sys: &mut dyn super::SystemPort) {
        let plan =
            super::script::Recording::reload(self.url(), self.session.recording.as_deref(), true);
        self.load(sys);
        self.session.recording = Some(plan);
    }

    pub(super) fn inspectable(&self) -> bool {
        self.panel == Panel::Page
    }
    pub(super) fn inspect_toggle(&mut self, ui: &mut Ui, scope: u64, preset: Option<usize>) {
        if !self.inspectable() {
            return;
        }
        if self.inspector.is_some() && preset.is_none() {
            self.inspector = None;
            self.session.console.cancel();
            self.session.end_debugger();
            ui.focus = None;
            ui.hide_keyboard = true;
        } else {
            let home = self.url() == location::HOME;
            let tools = self.inspector.get_or_insert_with(|| {
                Box::new(Inspector {
                    opening: ui.now,
                    ..Default::default()
                })
            });
            // A fresh tab has no page realm. Let users watch the first
            // request without exposing the trusted home controls as a DOM.
            let selected = preset.unwrap_or(if home { NETWORK } else { ELEMENTS });
            tools.panel = if ui.views.browser.inspector.contains(selected) {
                selected
            } else {
                ELEMENTS
            };
            tools.pick = !home && preset == Some(ELEMENTS);
            tools.enter = !home && tools.panel == CONSOLE;
            ui.focus = if home {
                None
            } else if tools.enter {
                Some(command(tool(scope, self.slot)))
            } else if tools.journal_panel() || tools.panel == SOURCES {
                Some(journal::table(tool(scope, self.slot), tools.panel))
            } else {
                None
            };
            ui.hide_keyboard = !tools.enter;
        }
        ui.keys_taken = true;
        ui.anims.mark_active();
    }

    // Home has no document or request table to focus. A user who opened
    // Network there should be able to filter the first navigation with F6.
    // Only the trusted address bar submission can transfer that focus.
    pub(super) fn focus_network_after_home(&self, ui: &mut Ui, scope: u64) {
        if self.url() != location::HOME
            && self.panel == Panel::Page
            && self.inspector.as_ref().is_some_and(|tools| tools.panel == NETWORK)
        {
            ui.focus = Some(journal::table(tool(scope, self.slot), NETWORK));
            ui.keys_taken = true; // Enter submitted the address, not a request row.
        }
    }

    pub(super) fn inspect_keys(&mut self, ui: &mut Ui, scope: u64) -> bool {
        if !self.inspectable() {
            return false;
        }
        let home = self.url() == location::HOME;
        let input = &ui.input;
        if input.pressed(Key::F(12)) || input.ctrl_shift('i') {
            self.inspect_toggle(ui, scope, None);
        } else if input.ctrl_shift('c') {
            self.inspect_toggle(ui, scope, Some(ELEMENTS));
        } else if input.ctrl_shift('j') || input.ctrl_shift('k') {
            self.inspect_toggle(ui, scope, Some(CONSOLE));
        } else if input.ctrl_shift('y') {
            self.inspect_toggle(ui, scope, Some(SOURCES));
        } else if input.ctrl_shift('m') && ui.views.browser.inspector.contains(STORAGE) {
            self.inspect_toggle(ui, scope, Some(STORAGE));
        } else if input.ctrl_shift('e') {
            self.inspect_toggle(ui, scope, Some(NETWORK));
        } else if let Some(tools) = self.inspector.as_mut() {
            if home {
                if ui.focus.is_none() && input.pressed(Key::Escape) {
                    self.inspect_toggle(ui, scope, None);
                    return true;
                }
                return false;
            }
            let key = tool(scope, self.slot);
            let owns = tools.owns_input(ui, key);
            if tools.panel == STYLES
                && !tools.pick
                && ui.focus.is_none()
                && ui.input.ctrl_shift('g')
                && tools.grid.toggle(ui)
            {
                ui.keys_taken = true;
                return true;
            }
            if (owns || ui.focus.is_none()) && tools.journal_keys(ui, key) {
                return true;
            }
            let input = &ui.input;
            if input.pressed(Key::Escape) && (owns || tools.pick || ui.focus.is_none()) {
                if tools.panel == STORAGE && tools.storage.dismiss() {
                    ui.keys_taken = true;
                    ui.anims.mark_active();
                    return true;
                }
                if tools.panel == SOURCES && tools.sources.dismiss_trace(ui, key) {
                    return true;
                }
                if tools.pick {
                    tools.pick = false;
                    ui.keys_taken = true;
                } else {
                    self.inspect_toggle(ui, scope, None);
                }
            } else if owns {
                return ui.focus != Some(journal::table(key, tools.panel))
                    || !input.keys.iter().any(|e| e.down && e.mods.ctrl && !e.mods.alt)
                    || input.ctrl('c');
            }
        }
        false
    }

    pub(super) fn inspect_page(
        &mut self,
        cx: &mut AppCx,
        scope: u64,
        area: Rect,
        advance: Option<bool>,
    ) {
        let Some(mut tools) = self.inspector.take() else {
            return;
        };
        let scope = tool(scope, self.slot);
        let epoch = self.epoch;
        let (page, bar, side) = tools.split(cx.ui, area);
        let d = cx.ui.views.browser;
        if page.w > 32. && page.h > 32. {
            let home = self.url() == location::HOME;
            let pane = self.page_viewport(page, d);
            cx.ui.push_clip(page, 0.);
            if cx.ui.left_pressed() && page.contains(cx.ui.mouse) && tools.owns_input(cx.ui, scope)
            {
                cx.ui.focus = None;
            }
            let mask = tools.pick
                || bar.contains(cx.ui.mouse)
                || tools.owns_input(cx.ui, scope) && !cx.ui.left_pressed();
            let held = mask.then(|| cx.ui.hold_input());
            if home {
                self.home(cx, page, 0.);
            } else {
                self.page(cx, pane, advance);
            }
            if let Some(held) = held {
                cx.ui.resume_input(held);
            }
            if !home && epoch == self.epoch && self.problem.is_none() && self.pending.is_none() {
                let (_, viewport) = pane.split_top(if self.find.is_some() { 24. } else { 0. });
                tools.outline(cx.ui, scope, self, viewport);
            }
            cx.ui.pop_clip();
        }
        if epoch != self.epoch {
            tools.navigation();
        }
        if bar.w < 120. || bar.h < 64. {
            tools.export = None;
            self.inspector = Some(tools);
            return;
        }
        if tools.draw(cx, scope, self, bar, side) {
            tools.publish(cx, self);
            let restart = core::mem::take(&mut tools.sources.restart);
            self.inspector = Some(tools);
            if restart {
                self.restart_debugger(cx.sys);
                cx.ui.focus = Some(journal::table(scope, SOURCES));
                cx.ui.hide_keyboard = true;
                cx.ui.anims.mark_active();
            }
        } else {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
            self.session.console.cancel();
            self.session.end_debugger();
        }
    }
}

impl Inspector {
    pub fn navigation(&mut self) {
        *self = Self {
            panel: self.panel,
            size: self.size,
            dock: self.dock,
            ..Default::default()
        };
    }
    fn split(&self, ui: &Ui, area: Rect) -> (Rect, Rect, bool) {
        let d = ui.views.browser;
        let side = area.w >= 604.
            && self.dock.unwrap_or(match d.inspect_position {
                1 => false,
                2 => true,
                _ => area.w >= 840. || area.w >= 680. && area.h < 400.,
            });
        let (page, bar) = if side {
            let desired = if self.size[1] > 0. {
                self.size[1]
            } else {
                d.inspect_width
            };
            area.split_right(desired.clamp(294., (area.w - 284.).min(760.)))
        } else {
            let desired = if self.size[0] > 0. {
                self.size[0]
            } else {
                area.h * d.inspect_height
            };
            let height = if area.h < 216. {
                area.h
            } else {
                desired.clamp(142., area.h - 65.)
            };
            area.split_bottom(height)
        };
        (page, bar, side)
    }
    fn outline(&mut self, ui: &mut Ui, scope: u64, tab: &Tab, view: Rect) {
        let doc = &tab.document;
        if doc.boxes.is_empty() || doc.boxes.len() != tab.layout.boxes.len() {
            return;
        }
        let delta = Vec2::new(view.x, view.y - tab.visible_scroll);
        let mut frame = None;
        if self.pick {
            let response = ui.interact(id2(scope, 33), view);
            if response.hovered {
                ui.cursor = CursorKind::Hand;
                if let Some((i, bounds)) = Forms::inspect_target(
                    &tab.layout,
                    doc,
                    &tab.motion,
                    ui.mouse.sub(delta),
                    tab.visible_scroll,
                ) {
                    frame = Some(bounds);
                    if response.clicked && !ui.panning() {
                        self.pick = false;
                        self.select(doc.tree.nodes[i].key);
                        self.reveal = true;
                        self.folded.clear();
                        self.signature = None;
                        ui.anims.mark_active();
                    }
                }
            }
        } else if matches!(self.panel, ELEMENTS | STYLES)
            && let Some(key) = self.picked
            && let Some(i) = doc.tree.index(key)
        {
            if let Some(bi) = self.outline_box(doc, i) {
                let g = &tab.layout.boxes[bi];
                let mut bounds = tab
                    .layout
                    .project(&tab.motion, bi, tab.visible_scroll)
                    .apply(g.bounds);
                if let Some(clip) = g.clip {
                    let clip = tab
                        .layout
                        .project(&tab.motion, g.clip_parent, tab.visible_scroll)
                        .apply(clip);
                    bounds = bounds.intersect(&clip);
                }
                frame = Some(bounds);
            } else if let Some(f) = tab
                .layout
                .fragments
                .iter()
                .find(|f| doc.spans[f.span].style.target == i)
            {
                frame = Some(f.bounds);
            }
        }
        if self.panel == STYLES
            && !self.pick
            && self.style_key.is_some_and(|(key, rev)| {
                self.picked.is_none_or(|pick| pick == key) && rev == doc.geometry_revision
            })
        {
            self.grid.draw(ui, tab, view, delta);
        }
        if let Some(mark) = frame {
            let r = mark.translate(delta).intersect(&view);
            if !r.is_empty() {
                ui.p.rect(r, 2., Paint::Solid(ui.theme.accent.fade(0.19)));
                ui.p.stroke_rect(r, 2., 1.5, ui.theme.accent);
            }
        }
    }
    fn select(&mut self, key: u32) {
        if self.picked != Some(key) {
            self.style_key = None;
            self.scroll[STYLES] = 0.;
        }
        self.picked = Some(key);
    }

    fn draw(&mut self, cx: &mut AppCx, scope: u64, tab: &mut Tab, bar: Rect, side: bool) -> bool {
        let ui = &mut *cx.ui;
        let l = tab.language;
        let t = ui.theme;
        let d = ui.views.browser;
        if !d.inspector.contains(SOURCES) {
            tab.session.end_debugger();
        } else if self.sources.paused(tab) {
            self.panel = SOURCES;
            self.pick = false;
            self.enter = false;
            ui.focus = Some(journal::table(scope, SOURCES));
            ui.hide_keyboard = true;
        }
        if !d.inspector.contains(self.panel) {
            if self.owns_input(ui, scope) {
                ui.focus = None;
            }
            self.panel = ELEMENTS;
        }
        let (grip, content) = if side {
            bar.split_left(9.)
        } else {
            bar.split_top(10.)
        };
        let drag = ui.drag_area(id2(scope, 41), grip, &mut self.previous);
        let index = usize::from(side);
        if drag.double_clicked {
            self.size[index] = 0.;
        } else if drag.down {
            self.size[index] = if side {
                bar.w - drag.drag.x
            } else {
                bar.h - drag.drag.y
            };
        }
        ui.push_clip(bar, 0.);
        let fill = d.inspect_fill.color(t);
        ui.p.rect(bar, 0., Paint::Solid(fill));
        let divider = if side {
            grip.split_left(1.).0
        } else {
            grip.split_top(1.).0
        };
        ui.p.rect(divider, 0., Paint::Solid(t.ink.fade(0.11)));
        let handle = if side {
            grip.center_box(2.5, 38.)
        } else {
            grip.center_box(44., 3.)
        };
        ui.p.rect(
            handle,
            1.5,
            Paint::Solid(if drag.hovered || drag.down {
                t.accent
            } else {
                t.ink.fade(0.19)
            }),
        );
        let dt = (ui.now - self.opening) as f32;
        let reveal = if ui.look.animations && d.inspect_motion > 0. {
            (dt / d.inspect_motion).clamp(0., 1.)
        } else {
            1.
        };
        if reveal < 1. {
            ui.anims.mark_active();
        }
        ui.p.push_opacity(1. - (1. - reveal) * (1. - reveal));
        let (nav, work) = content.split_top(41.);
        let nav = nav.inset_xy(5., 2.);
        let (nav, exit) = nav.split_right(33.);
        let open = !action(
            ui,
            id2(scope, 4),
            exit,
            Icon::IClose,
            l.text("Закрыть", "Close"),
            false,
        );
        let nav = if bar.w > 340. && ui.screen().w >= 620. {
            let (nav, dock) = nav.split_right(33.);
            if action(
                ui,
                id2(scope, 5),
                dock,
                if side {
                    Icon::IDownload
                } else {
                    Icon::IForward
                },
                l.text("Положение панели", "Move inspector"),
                false,
            ) {
                self.dock = Some(!side);
            }
            nav
        } else {
            nav
        };
        let home = tab.url() == location::HOME;
        let nav = if home {
            nav
        } else {
            let (pick, nav) = nav.split_left(35.);
            if action(
                ui,
                id2(scope, 6),
                pick,
                Icon::IFocus,
                l.text("Выбрать элемент", "Pick an element"),
                self.pick,
            ) {
                self.pick = !self.pick;
                self.panel = ELEMENTS;
                ui.focus = None;
                ui.hide_keyboard = true;
            }
            nav
        };
        let width = (nav.w / d.inspector.iter().len() as f32).min(123.);
        let items = captions(l);
        let labels = width >= 80.
            && d.inspector
                .iter()
                .all(|i| ui.p.measure(&text::LABEL_SM, items[i].0) + 37. <= width);
        for (position, i) in d.inspector.iter().enumerate() {
            let button = Rect::new(nav.x + position as f32 * width, nav.y, width, nav.h);
            let (name, glyph) = items[i];
            let id = id2(scope, 10 + i as u64);
            let chosen = self.panel == i;
            let hit = ui.interact(id, button);
            let k = ui.anim(
                id2(id, 1),
                if chosen { 1. } else { 0. },
                d.inspect_motion,
                Ease::Soft,
            );
            let hover = ui.hover_t(id, hit.hovered);
            ui.p.rect(
                button.inset(1.5),
                10.,
                Paint::Solid(t.accent.fade(0.12 * k + hover * 0.065)),
            );
            let ink = t.ink.mix(t.accent_text, k);
            tab_face(ui, button, glyph, name, ink, labels);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.show_tooltip(name, button);
            }
            if hit.clicked {
                self.panel = i;
                self.pick = false;
                self.enter = false;
                ui.focus = (!home && (self.journal_panel() || i == SOURCES))
                    .then_some(journal::table(scope, i));
                ui.hide_keyboard = true;
            }
        }
        if !open {
            self.pick = false;
        }
        if ui.focus == Some(command(scope)) && self.panel != CONSOLE {
            ui.focus = None;
        }
        if self.panel != STORAGE || !open {
            self.storage = storage::Storage::default();
        }
        if home {
            // Only the selected panel and docking controls are active until
            // a document loads. No evaluation, storage, export or picking.
            if work.h >= 44. {
                let (title, rest) = work.inset_xy(12., 5.).split_top(28.);
                ui.p.text_in(title, &text::LABEL_MD, items[self.panel].0, t.ink, 0.);
                ui.p.text_in(
                    rest.split_top(22.).0,
                    &text::LABEL_SM,
                    l.text("Откройте страницу для проверки", "Open a page to inspect it"),
                    t.ink_muted,
                    0.,
                );
            }
        } else if self.panel == STORAGE && work.h >= 44. {
            self.storage.display(ui, id2(scope, 0xd1), tab, work);
        } else if self.panel == SOURCES && work.h >= 44. {
            self.sources.display(ui, scope, tab, work);
        } else if work.h >= 44. {
            let (title, body) = work.split_top(32.);
            let body = if self.journal_panel() {
                self.journal_header(ui, scope, tab, title, body)
            } else {
                let label_area = title.inset_xy(11., 0.);
                let (label_area, stats) = label_area.split_left(108.);
                ui.p.text_in(
                    label_area,
                    &text::LABEL_MD,
                    captions(l)[self.panel].0,
                    t.ink,
                    0.,
                );
                let figure = match self.panel {
                    ELEMENTS | STYLES => format!(
                        "{} × {} · {} DOM",
                        tab.document.view.width as usize,
                        tab.document.view.height as usize,
                        tab.document.tree.nodes.len()
                    ),
                    _ => format!("{:.0} fps", ui.input.fps),
                };
                ui.p.text_in(stats, &text::LABEL_SM, &figure, t.ink_muted, 1.);
                body
            };
            if !body.is_empty() {
                ui.push_clip(body, 0.);
                let id = id2(scope, 60 + self.panel as u64);
                match self.panel {
                    CONSOLE => self.terminal(ui, scope, id, tab, body),
                    NETWORK => self.transfers(ui, scope, id, tab, body),
                    STYLES => self.properties(ui, id, tab, body),
                    METRICS => self.metrics(ui, id, tab, body),
                    _ => self.elements(ui, id, tab, body),
                }
                ui.pop_clip();
            }
        }
        ui.p.pop_opacity();
        ui.pop_clip();
        open
    }
}

fn action(ui: &mut Ui, id: u64, r: Rect, icon: Icon, tip: &str, active: bool) -> bool {
    let hit = ui.interact(id, r);
    let t = ui.theme;
    let v = ui.hover_t(id, hit.hovered || active);
    ui.p.rect(r.inset(2.), 9., Paint::Solid(t.accent.fade(0.14 * v)));
    ui.icon(
        icon,
        r.center_box(17., 17.),
        if active { t.accent_text } else { t.ink },
    );
    if hit.hovered {
        ui.cursor = CursorKind::Hand;
        ui.show_tooltip(tip, r);
    }
    hit.clicked && !ui.panning()
}
fn mono(ui: &mut Ui, area: Rect, line: &str, ink: Color) {
    ui.p.text_in(area, &text::MONO_SM, line, ink, 0.);
}
fn content(
    ui: &mut Ui,
    id: u64,
    r: Rect,
    offset: &mut f32,
    len: usize,
    step: f32,
) -> impl Iterator<Item = (usize, Rect)> + use<> {
    let y = ui.scroll(id, r, len as f32 * step, offset);
    let first = (y / step).max(0.) as usize;
    let last = (first + (r.h / step) as usize + 2).min(len);
    (first..last).map(move |i| (i, Rect::new(r.x, r.y + i as f32 * step - y, r.w, step)))
}

fn no_results(ui: &mut Ui, r: Rect, l: Language) {
    ui.p.text_in(
        r,
        &text::LABEL_SM,
        l.text("Нет совпадений", "No matching entries"),
        ui.theme.ink_muted,
        0.5,
    );
}
