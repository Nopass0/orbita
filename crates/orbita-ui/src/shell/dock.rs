//! The dock projection of actual desktop windows, favorite applications and actions.

use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

use super::Desktop;
use crate::{
    anim::{Ease, Spring},
    apps::AppKind,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    math,
    tokens::{motion, radius, text},
    ui::{CursorKind, Id, MenuItem, id, id2},
};

const LAYER: u32 = 10_001;
const PIN_FILE: &str = "/home/user/.orbita-dock";
const MAX_CARDS: usize = 4;

#[derive(Clone)]
pub(super) struct Source {
    physical: Rect,
    instances: Range<usize>,
}

/// Only registered built-ins have a stable, shared launcher action. A
/// package host (e.g. elf) can display several unrelated applications at
/// once, so each other window gets its own non-pinnable item and input ID.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Item {
    pub(super) kind: AppKind,
    window: Option<u64>,
}

impl From<AppKind> for Item {
    fn from(kind: AppKind) -> Self {
        Self { kind, window: None }
    }
}

impl Item {
    pub(super) fn key(self, base: Id) -> Id {
        let key = id2(base, id(self.kind.key()));
        self.window.map_or(key, |wid| id2(key, wid))
    }

    pub(super) fn owns(self, w: &super::Window) -> bool {
        !w.closing && w.kind() == self.kind && self.window.is_none_or(|wid| w.id == wid)
    }

    pub(super) fn paint(self, d: &mut Desktop, rect: Rect, animated: Option<f32>) {
        if let Some(art) = d.windows.iter().rev()
            .find(|w| self.owns(w)).and_then(|w| w.icon.as_ref())
        {
            crate::apps::icon_pack::custom(&mut d.ui, rect, art.0.clone());
        } else if let Some(size) = animated {
            crate::apps::icon_pack::animated(&mut d.ui, self.kind, rect, size);
        } else {
            crate::apps::draw_app_icon(&mut d.ui, self.kind, rect, false);
        }
    }
}

#[derive(Clone, Copy)]
enum MenuAction {
    Open(AppKind),
    TogglePin(AppKind),
    Close(u64),
}

pub(super) struct Dock {
    pins: Vec<AppKind>,
    // Keep manual pin changes tied to the document that they were made in.
    preset: Vec<AppKind>,
    hover: Option<Item>,
    hover_since: f64,
    preview_duration: f32,
    // One continuous response per visible icon, including when a pointer
    // reverses over a cell before the preceding animation has ended.
    lifts: Vec<(Item, Spring)>,
    menu: Option<(Id, Vec<MenuAction>)>,
    custom: bool,
    loaded: bool,
    revealed: bool,
    drag: Option<(AppKind, f32, bool)>,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            preset: AppKind::DOCK.to_vec(),
            lifts: Vec::new(),
            pins: AppKind::DOCK.to_vec(), hover: None, hover_since: 0.0, preview_duration: 0.0,
            menu: None, loaded: false, custom: false, revealed: false, drag: None,
        }
    }
}

impl Dock {
    pub(super) fn from_skin(pins: &[AppKind]) -> Self {
        Self { pins: pins.to_vec(), preset: pins.to_vec(), ..Self::default() }
    }

    #[cfg(all(test, feature = "system"))]
    fn new(pins: &[AppKind], port: &mut dyn crate::system::SystemPort) -> Self {
        let mut dock = Self::from_skin(pins);
        dock.load(port);
        dock
    }

    pub(super) fn pins(&self) -> &[AppKind] {
        &self.pins
    }

    pub(super) fn apply_design(&mut self, defaults: &[AppKind], ui: &mut crate::ui::Ui) {
        if !self.custom {
            self.preset = defaults.to_vec();
            self.pins.clear();
            self.pins.extend_from_slice(defaults);
        }
        self.hover = None;
        if let Some((owner, _)) = self.menu.take() {
            if ui.popup_open_for(owner) { ui.popup = None; }
            ui.take_popup_result(owner);
        }
    }

    fn profile_header(&self) -> String {
        let mut header = String::from("orbita-dock-v2");
        for pin in &self.preset {
            header.push(' ');
            header.push_str(pin.key());
        }
        header
    }

    /// Loads one bounded and versioned profile. Bad or missing files keep defaults.
    pub(super) fn load(&mut self, port: &mut dyn crate::system::SystemPort) {
        if self.loaded { return }
        self.loaded = true;
        let Some(raw) = port.read_limited(PIN_FILE, 512) else { return };
        let Ok(raw) = str::from_utf8(&raw) else { return };
        let Some((version, keys)) = raw.split_once('\n') else { return };
        let legacy = version == "orbita-dock-v1" && self.preset == AppKind::DOCK;
        if !legacy && version != self.profile_header() { return }
        self.pins = decode_pins(keys);
        self.custom = true;
    }

    fn move_pin(&mut self, kind: AppKind, slot: usize) -> bool {
        if slot == 0 || slot >= self.pins.len() || kind == AppKind::About { return false; }
        let Some(at) = self.pins.iter().position(|&pin| pin == kind) else { return false; };
        if at == slot { return false; }
        self.pins.remove(at);
        self.pins.insert(slot,kind);
        true
    }

    pub(super) fn entries(&self, windows: &[super::Window]) -> Vec<Item> {
        let running = windows.iter().filter(|w| !w.closing);
        let bundled = running.clone().map(|w| w.kind()).filter(|&kind| kind != AppKind::Native);
        let mut items: Vec<Item> = groups(&self.pins, bundled).into_iter().map(Item::from).collect();
        items.extend(running.filter(|w| w.kind() == AppKind::Native)
            .map(|w| Item { kind: AppKind::Native, window: Some(w.id) }));
        // Focus reorders the window stack, but must not move a target between
        // a press and its release.
        items[self.pins.len()..].sort_by_key(|entry| (entry.kind.key(), entry.window));
        items
    }

    /// Saves stable keys instead of window IDs (which only live for a session).
    fn toggle_pin(&mut self, kind: AppKind, port: &mut dyn crate::system::SystemPort) -> bool {
        if matches!(kind, AppKind::About | AppKind::Native) { return true }
        self.custom = true;
        if let Some(at) = self.pins.iter().position(|&pin| pin == kind) {
            self.pins.remove(at);
        } else {
            self.pins.push(kind);
        }
        self.save(port)
    }

    fn save(&self, port: &mut dyn crate::system::SystemPort) -> bool {
        let mut profile = self.profile_header();
        profile.push('\n');
        for item in &self.pins {
            profile.push_str(item.key());
            profile.push('\n');
        }
        port.write_file(PIN_FILE, profile.as_bytes()).is_ok()
    }
}

/// Keeps first occurrence and an unremovable launcher, skipping unavailable keys.
fn decode_pins(keys: &str) -> Vec<AppKind> {
    let mut pins = alloc::vec![AppKind::About];
    for key in keys.lines() {
        if let Some(kind) = AppKind::from_key(key) {
            if !pins.contains(&kind) {
                pins.push(kind);
            }
        }
    }
    pins
}

/// Pinned order is stable. Unpinned running apps appear together, once per kind.
fn groups(pins: &[AppKind], running: impl Iterator<Item = AppKind>) -> Vec<AppKind> {
    let mut result = pins.to_vec();
    for kind in running {
        if !result.contains(&kind) {
            result.push(kind);
        }
    }
    result
}

impl super::Window {
    /// Captures a zero-copy reference into the current frame only.
    pub(super) fn dock_source(&mut self, physical: Rect, instances: Range<usize>) {
        self.dock_source = Some(Source { physical, instances });
    }
}

pub(super) fn open_or_toggle(d: &mut Desktop, entry: impl Into<Item>) {
    let entry = entry.into();
    let kind = entry.kind;
    if kind == AppKind::About { d.toggle_launcher(); return; }
    let found = d.windows.iter().rev().find(|w| entry.owns(w))
        .map(|w| (w.id, w.minimized));
    match found {
        Some((wid, false)) if d.focused == Some(wid) => d.set_minimized(wid, true),
        Some((wid, _)) => d.set_minimized(wid, false),
        None if kind == AppKind::Native => return,
        None => { d.open(kind, None); }
    }
    d.launcher.open = false;
}

pub(super) fn launch_menu(d: &mut Desktop, kind: AppKind, recent: Option<u64>, owner: Id) {
    let mut actions = Vec::new();
    if kind!=AppKind::Native { actions.push(MenuAction::Open(kind)); }
    let mut items = alloc::vec![MenuItem::new("Новое окно", Some(Icon::IPlus))];
    if kind==AppKind::Native { items.clear(); }
    else if kind != AppKind::About {
        let pinned = d.dock.pins.contains(&kind);
        items.push(MenuItem::new(if pinned { "Открепить от дока" } else { "Закрепить в доке" }, None));
        actions.push(MenuAction::TogglePin(kind));
    }
    if let Some(wid) = recent {
        items.push(MenuItem::new("Закрыть окно", Some(Icon::IClose)).danger());
        actions.push(MenuAction::Close(wid));
    }
    if items.is_empty() { return; }
    d.ui.open_popup(owner, d.ui.mouse, 220.0, items);
    d.dock.menu = Some((owner, actions));
}

pub(super) fn perform_menu(d: &mut Desktop) {
    let Some((owner, actions)) = &d.dock.menu else { return };
    if let Some(choice) = d.ui.take_popup_result(*owner) {
        let action = actions.get(choice).copied();
        d.dock.menu = None;
        match action {
            Some(MenuAction::Open(kind)) => { d.launch(kind, None); }
            Some(MenuAction::Close(wid)) => d.close(wid),
            Some(MenuAction::TogglePin(kind)) => {
                if !d.dock.toggle_pin(kind, d.sys.as_mut()) {
                    d.notify(super::Notice::new("Док", "Настройки закрепления не записаны", super::Status::Warning));
                }
            }
            None => {}
        }
    } else if !d.ui.popup_open_for(*owner) {
        d.dock.menu = None;
    }
}

pub(super) fn hover(d: &mut Desktop, entry: Item) {
    if d.design.dock_preview && d.dock.hover != Some(entry) {
        d.dock.hover = Some(entry);
        d.dock.hover_since = d.ui.now;
        d.dock.preview_duration = d.design.dock_preview_duration * d.ui.look.motion_factor();
    }
}

fn frame_rect(bounds: Rect, (w, h): (usize, usize)) -> Option<Rect> {
    if w == 0 || h == 0 || bounds.w < 1. || bounds.h < 1. { return None; }
    let scale = (bounds.w / w as f32).min(bounds.h / h as f32);
    Some(bounds.center_box(w as f32 * scale, h as f32 * scale))
}

/// Shows actual window draw commands, normalizing them into each card.
/// For minimized windows without live content the card stays actionable.
pub(super) fn thumbnails(d: &mut Desktop, dock: Rect, screen: Rect, kinds: &[Item], item: f32, gap: f32) {
    let Some(entry) = d.dock.hover else { return };
    let kind = entry.kind;
    if d.ui.popup.is_some() || !d.design.dock_preview {
        d.dock.hover = None;
        return;
    }
    let Some(index) = kinds.iter().position(|&k| k == entry) else { d.dock.hover = None; return };
    let running = d.windows.iter().rev().filter(|w| entry.owns(w)).count();
    if running == 0 { d.dock.hover = None; return }
    let count = running.min(MAX_CARDS);
    let [pref_w, pref_h] = d.design.dock_preview_size;
    let cell = (if count > 1 { pref_w.min(152.) } else { pref_w })
        .min((screen.w - 24.0).max(32.0) / count as f32);
    let height = (if count > 1 { pref_h.min(114.) } else { pref_h })
        .min((dock.y - screen.y - 14.).max(48.));
    let panel_w = cell * count as f32 + 12.0;
    let anchor = dock.x + 14.0 + index as f32 * (item + gap) + item * 0.5;
    let panel_x = (anchor - panel_w * 0.5).max(screen.x+4.).min((screen.right() - panel_w - 4.0).max(screen.x+4.));
    let mut panel = Rect::new(panel_x, dock.y - height - 10., panel_w, height);
    let bridge = Rect::new(panel.x, panel.y, panel.w, dock.y - panel.y + 3.0);
    let own = Rect::new(anchor - item * 0.5, dock.y, item, dock.h);
    if !bridge.contains(d.ui.mouse) && !own.contains(d.ui.mouse) {
        d.dock.hover = None;
        return;
    }
    if !d.ui.look.animations { d.dock.preview_duration = 0.; }
    let age = (d.ui.now - d.dock.hover_since) as f32 - d.design.dock_preview_delay;
    if age < 0. {
        d.ui.anims.mark_active();
        return;
    }
    d.ui.layer(LAYER, bridge);
    let t = d.ui.theme;
    let duration = d.dock.preview_duration;
    let shown = if duration > 0. {
        math::smoothstep(0., duration, age)
    } else { 1. };
    if shown < 1. { d.ui.anims.mark_active(); }
    panel.y += (1. - shown) * 7.;
    d.ui.p.push_opacity(shown);
    let style = d.ui.glass_style();
    let shadows = d.ui.glass_shadow();
    d.ui.sheet(panel, radius::LG, &style, &shadows);
    let mut clicked = None;
    let mut secondary = None;
    for (i, w) in d.windows.iter().rev().filter(|w| entry.owns(w)).take(count).enumerate() {
        let card = Rect::new(panel.x + 6.0 + cell * i as f32, panel.y + 6.0, cell - 6.0, panel.h - 12.0);
        let key = id2(id("dock-preview"), w.id);
        let resp = d.ui.interact(key, card);
        if resp.hovered { d.ui.cursor = CursorKind::Hand; }
        if resp.clicked { clicked = Some(w.id); }
        if resp.right_clicked { secondary = Some((key, w.id)); }
        let m = super::window_controls::motion(&mut d.ui, key, resp, false, d.design.dock_duration);
        let bg = t.surface_sunken.mix(t.accent_soft, m.hover).mix(t.accent_line, m.press * 0.12);
        d.ui.p.rect(card, radius::SM, Paint::Solid(bg));
        let image = Rect::new(card.x + 4.0, card.y + 4.0, card.w - 8.0, card.h - 29.0);
        let painted = if let crate::apps::App::Native(view) = &w.app
            && let Some(source) = view.dock_frame()
            && let Some(card) = frame_rect(image, source.1.dimensions())
        {
            d.ui.p.bitmap_card(card, radius::SM, t.surface_sunken, || Some(source));
            true
        } else {
            w.dock_source.as_ref().is_some_and(|source| {
                d.ui.p.replay_thumbnail(source.instances.clone(), source.physical, image)
            })
        };
        if !painted {
            let stamp = image.center_box(35., 35.);
            if let Some(art) = &w.icon {
                crate::apps::icon_pack::custom(&mut d.ui, stamp, art.0.clone());
            } else {
                d.design.app_icon(&mut d.ui, d.settings.icon_style, kind, stamp, true);
            }
        }
        let title = d.ui.locale.window(&w.app, d.settings.language);
        let label = if w.minimized { format!("↘ {title}") } else { title };
        let label_rect = Rect::new(card.x + 5.0, image.bottom() + 1.0, card.w - 10.0, 24.0);
        d.ui.push_clip(label_rect, 0.0);
        d.ui.p.text_in(label_rect, &text::LABEL_SM, &label, t.ink, 0.5);
        d.ui.pop_clip();
    }
    d.ui.p.pop_opacity();
    if let Some(wid) = clicked { d.set_minimized(wid, false); }
    if let Some((owner, wid)) = secondary { launch_menu(d, kind, Some(wid), owner); }
}

fn follow_lift(state: &mut Spring, target: f32, elapsed: f32, duration: f32) -> f32 {
    if duration <= 0. {
        *state = Spring::new(target);
    } else if !state.settled(target) {
        // Time spent idle before a new hover does not belong to its first
        // frame. A continuing gesture follows actual elapsed time.
        let dt = if state.velocity == 0. { elapsed.min(1. / 60.) } else { elapsed };
        state.step(target, dt, (9. / duration).clamp(14., 80.));
    }
    state.value.clamp(0., 1.)
}

#[test]
fn dock_follows_motion_across_refresh_rates_and_snaps_when_disabled() {
    for hz in [30, 60, 120, 240] {
        let mut lift = Spring::default();
        let mut previous = 0.;
        let dt = 1. / hz as f32;
        for _ in 0..(hz/5) {
            let value = follow_lift(&mut lift, 1., dt, 0.27);
            assert!(value >= previous && value - previous < 0.42);
            previous = value;
        }
        assert!(previous > 0.96);
        let v = follow_lift(&mut lift, 0., dt, 0.27);
        assert!(v > 0.65 && v < previous);
        for _ in 0..hz { follow_lift(&mut lift, 0., dt, 0.27); }
        assert!(lift.settled(0.));
        assert_eq!(follow_lift(&mut lift, 1., dt, 0.), 1.);
        assert!(lift.settled(1.));
    }
}

// Keep the existing centre, neighbouring and resting sizes. Interpolating
// between them avoids a step when the pointer crosses adjacent cells.
fn magnification(distance: f32) -> f32 {
    if distance < 1. {
        math::lerp(1., 0.42, math::smoothstep(0., 1., distance))
    } else {
        0.42 * (1. - math::smoothstep(1., 1.5, distance))
    }
}

#[cfg(test)]
#[test]
fn dock_magnification_is_continuous_across_cell_edges() {
    assert_eq!(magnification(0.), 1.);
    assert_eq!(magnification(1.), 0.42);
    assert_eq!(magnification(1.5), 0.);
    let mut prev = 1.;
    for i in 1..=200 {
        let current = magnification(i as f32 / 100.);
        assert!(current <= prev && prev - current < 0.014);
        prev = current;
    }
}

// Fit the full running count (up to three marks) into the icon cell on
// narrow screens. The focused mark expands symmetrically around the group.
fn indicators(cell: Rect, count: usize, dot: f32, first: f32) -> impl Iterator<Item = Rect> {
    let count = count.min(3);
    let span = first + count.saturating_sub(1) as f32 * (dot + 3.);
    let scale = (cell.w / span).min(1.);
    let left = cell.center().x - span * scale * 0.5;
    (0..count).map(move |i| {
        let x = if i == 0 { 0. } else { first + 3. + (i - 1) as f32 * (dot + 3.) };
        let w = if i == 0 { first } else { dot };
        Rect::new(left + x * scale, cell.bottom() + 6. - dot * 0.5, w * scale, dot)
    })
}

#[test]
fn running_marks_stay_centered_and_separate_on_narrow_docks() {
    for width in [12., 24., 44., 72.] {
        let cell = Rect::new(123., 11., width, width);
        for running in 1..=6 {
            for active in [4., 14., 24.] {
                let marks: Vec<_> = indicators(cell, running, 4., active).collect();
                assert_eq!(marks.len(), running.min(3));
                let left = marks[0].x;
                let right = marks.last().unwrap().right();
                assert!(left >= cell.x && right <= cell.right() + 0.0001);
                assert!(((left + right) * 0.5 - cell.center().x).abs() < 0.0001);
                assert!(marks.windows(2).all(|pair| pair[0].right() < pair[1].x));
            }
        }
    }
}

/// Draws dock buttons, live indicators and hover cards from the desktop inventory.
/// The same tile size and bottom inset are used by first placement and
/// rendering. More running apps can only make the row shorter.
fn metrics(d: &Desktop) -> (f32, f32) {
    let size = if d.design.workspace && d.settings.dock_size == super::Settings::default().dock_size {
        d.design.dock_size
    } else {
        f32::from(d.settings.dock_size)
    };
    (size, if d.design.workspace { d.design.dock_margin } else { 14. })
}

pub(super) fn placement_inset(d: &Desktop) -> f32 {
    if d.phone.is_some() { return 0.; }
    if d.design.dock && (!d.settings.bottom || !d.design.panel) {
        let (size, margin) = metrics(d);
        // 20 for the frame and 8 for its interactive padding.
        size + margin + 28.
    } else if d.settings.bottom {
        d.panel_height() + 8.
    } else {
        8.
    }
}

pub(super) fn draw(d: &mut Desktop) {
    let screen = d.ui.primary_screen();
    let t = d.ui.theme;
    let mut skin = d.skin.style;
    let (size, margin) = metrics(d);
    if d.design.workspace {
        skin.dock_gap=d.design.dock_gap;
        skin.dock_radius=d.design.dock_radius;
        skin.dock_lift=d.design.dock_lift;
    }
    let kinds = d.dock.entries(&d.windows);
    let pinned = d.dock.pins().len();
    let n = kinds.len() as f32;
    let gap = skin.dock_gap.min((screen.w / n * 0.32).max(2.));
    let item = size.min(((screen.w - 36.0 - (n - 1.0) * gap) / n).max(12.0));
    let w = n * item + (n - 1.0) * gap + 28.0;
    let h = item + 20.0;
    let hide = d.settings.auto_hide && d.focused_index().map(|i| d.windows[i].maximized && !d.windows[i].minimized).unwrap_or(false);
    let expanded = Rect::new(screen.x+(screen.w - w)*0.5-12., screen.bottom()-h-30., w+24., h+30.);
    d.dock.revealed = !hide || (screen.contains(d.ui.mouse) && d.ui.mouse.y > screen.bottom() - 12.) ||
        (d.dock.revealed && expanded.contains(d.ui.mouse)) || d.dock.hover.is_some()
        || d.dock.menu.is_some() || d.dock.drag.is_some();
    let hidden = d.ui.anim(id("dock-hide"), if d.dock.revealed { 0. } else { 1. }, motion::BASE, Ease::Out);
    let rise = d.ui.anim(id("dock-rise"), 1.0, motion::SLOW, Ease::Out);
    let y = screen.bottom() - h - margin + (1.0 - rise) * 24.0 + hidden * (h + 30.0);
    let r = Rect::new(screen.x + (screen.w - w) * 0.5, y, w, h);
    d.ui.layer(LAYER, r.inset(-8.0));
    d.ui.p.push_opacity(rise);
    let mut style = d.ui.glass_style();
    let strength = d.ui.look.glass.min(100) as f32 * 0.01 * d.ui.look.blur.clamp(0., 1.);
    let opacity = 1. - (1. - skin.dock_opacity) * strength;
    style.fill = t.surface_raised.with_alpha(opacity);
    if opacity >= 1. { style.blur = 0.; }
    style.border = t.glass_border;
    let shadows = d.ui.glass_shadow();
    d.ui.sheet(r, skin.dock_radius, &style, &shadows);
    let over = d.ui.hovering(r.inset(-4.0));
    let mut floating = None;
    if let Some((kind, origin, mut moved)) = d.dock.drag {
        if math::abs(d.ui.mouse.x-origin) > 6. { moved = true; }
        if moved {
            let slot = ((d.ui.mouse.x - r.x - 14. + gap * 0.5) / (item+gap)) as usize;
            d.dock.move_pin(kind, slot.clamp(1, pinned.saturating_sub(1).max(1)));
            d.dock.hover = None;
            floating = Some(kind);
        }
        if d.ui.left_released() || !d.ui.input.buttons.has(crate::input::MouseButtons::LEFT) {
            if moved && !d.dock.save(d.sys.as_mut()) {
                d.notify(super::Notice::new("Док","Порядок не сохранён",super::Status::Warning));
            }
            d.dock.drag = None;
        } else {
            d.dock.drag = Some((kind,origin,moved));
        }
    }
    d.dock.lifts.truncate(kinds.len());
    let fit = (skin.dock_fit * d.ui.app_icons.scale.unwrap_or(1.)).min(1.);
    for (i, &entry) in kinds.iter().enumerate() {
        let kind = entry.kind;
        let cell = Rect::new(r.x + 14.0 + i as f32 * (item + gap), r.y + 10.0, item, item);
        let key = entry.key(id("dock"));
        let resp = d.ui.interact(key, cell);
        if resp.pressed && i > 0 && i < pinned {
            d.dock.drag = Some((kind,d.ui.mouse.x,false));
        }
        if floating == Some(kind) {
            if i == d.dock.lifts.len() {
                d.dock.lifts.push((entry, Spring::default()));
            }
            continue;
        }
        let dist = math::abs(d.ui.mouse.x - cell.center().x) / (item + gap);
        let target = if d.settings.magnify && over && floating.is_none() {
            magnification(dist)
        } else { 0. };
        let duration = if skin.desktop_flow && !d.design.workspace {
            skin.desktop_duration * 0.77
        } else { d.design.dock_duration };
        if i == d.dock.lifts.len() {
            d.dock.lifts.push((entry, Spring::default()));
        }
        let lift = &mut d.dock.lifts[i];
        if lift.0 != entry { *lift = (entry, Spring::default()); }
        let m = if skin.desktop_flow {
            let duration = duration * d.ui.look.motion_factor();
            let value = follow_lift(&mut lift.1, target, d.ui.dt, duration);
            if !lift.1.settled(target) { d.ui.anims.mark_active(); }
            value
        } else {
            let value = d.ui.anim(id2(key, 1), target, duration, Ease::Out);
            lift.1 = Spring::new(value);
            value
        };
        // Keep the hit cell fixed, including with magnification turned off.
        let state = super::window_controls::motion(&mut d.ui, key, resp, false, d.design.dock_duration);
        let size = item * fit * (1.0 + skin.dock_zoom.min(gap * 1.3 / item) * m);
        let ic = Rect::new(cell.center().x - size * 0.5, cell.bottom() - size - item * (1.-fit) * 0.5 - skin.dock_lift * m, size, size);
        let face = crate::apps::icon_pack::pressed(&mut d.ui, key, ic, resp.down);
        if state.hover > 0.001 {
            // Let only a narrow rim travel with the artwork. Its interaction
            // cell stays fixed even while the icon moves away from the pointer.
            let glow = face.inset(-gap.min(10.) * 0.22 * state.hover);
            let fill = t.accent_soft.mix(t.accent_line, 0.06 + 0.10 * state.press);
            let opacity = state.hover * (0.46 - 0.24 * m.min(1.));
            d.ui.p.rect(glow, glow.w * 0.26, Paint::Solid(fill.fade(opacity)));
        }
        entry.paint(d, face, Some(item * fit));
        let mut windows = d.windows.iter().rev().filter(|w| entry.owns(w));
        let recent = windows.next().map(|w| w.id);
        let running = recent.into_iter().count() + windows.count();
        if running > 0 {
            let selected = d.focused_index().is_some_and(|i| {
                let w = &d.windows[i];
                !w.minimized && entry.owns(w)
            });
            let focus = d.ui.anim(id2(key, 3), if selected { 1. } else { 0. },
                d.design.dock_duration, Ease::Soft);
            let first = math::lerp(d.design.indicator, d.design.active_indicator, focus);
            for (index, dot) in indicators(cell, running, d.design.indicator, first).enumerate() {
                let ink = if index == 0 { t.ink_muted.mix(t.accent, focus) } else { t.ink_muted };
                d.ui.p.rect(dot, dot.h * 0.5, Paint::Solid(ink));
            }
        }
        if resp.hovered {
            d.ui.cursor = CursorKind::Hand;
            if running == 0 {
                d.dock.hover = None;
                d.ui.show_tooltip(d.ui.locale.clone().app(kind, d.settings.language), ic);
            } else if d.design.dock_preview {
                hover(d, entry);
            } else {
                d.ui.show_tooltip(d.ui.locale.clone().app(kind, d.settings.language), ic);
            }
        }
        if resp.clicked && floating.is_none() { open_or_toggle(d, entry); }
        if resp.right_clicked { launch_menu(d, kind, recent, key); }
    }
    if let Some(kind) = floating {
        let center = d.ui.mouse.x.max(r.x+14.+item+gap+item*0.5).min(r.right()-14.-item*0.5);
        let lifted = Rect::new(center - item * 0.55, r.y-7., item * 1.1, item * 1.1);
        crate::apps::icon_pack::animated(&mut d.ui, kind, lifted, item * fit);
        d.ui.cursor = CursorKind::Move;
    }
    d.ui.p.pop_opacity();
    thumbnails(d, r, screen, &kinds, item, gap);
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;

    #[test]
    fn profile_is_bounded_and_keeps_launcher_and_first_position() {
        assert_eq!(decode_pins("calculator\nterminal\ncalculator\nunknown\n"), [
            AppKind::About, AppKind::Calculator, AppKind::Terminal,
        ]);
    }

    #[test]
    fn dock_lists_one_kind_for_several_instances_and_removes_closed_unpinned_apps() {
        let pins = [AppKind::About, AppKind::Files];
        assert_eq!(groups(&pins, [AppKind::Calculator, AppKind::Files, AppKind::Calculator].into_iter()),
            [AppKind::About, AppKind::Files, AppKind::Calculator]);
        assert_eq!(groups(&pins, [].into_iter()), pins);
    }

    fn frame(d: &mut Desktop, time: f64, at: (f32, f32), buttons: u8) {
        d.frame(&crate::input::FrameInput {
            time, width: 1280, height: 800, scale: 1.0,
            mouse: Some(crate::Vec2::new(at.0, at.1)),
            buttons: crate::input::MouseButtons(buttons),
            ..Default::default()
        });
    }

    #[test]
    fn real_mouse_frames_show_hover_cards_and_close_the_pointed_instance() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        let old = d.open(AppKind::Calculator, None);
        let new = d.open(AppKind::Calculator, None);
        let icon = (912., 749.);
        frame(&mut d, 1.0, icon, 0);
        frame(&mut d, 1.1, icon, 0);
        frame(&mut d, 1.4, icon, 0);
        let frame_before = d.ui.p.frame();
        // The card contains glyphs replayed into a bounded rectangle well
        // above the icon; an icon-only control would emit no glyph there.
        assert!(frame_before.instances.iter().any(|i|
            i.params[0] == crate::gfx::Kind::Glyph as u32 as f32
                && i.clip[0] > 750.0 && i.clip[2] < 1065.0 && i.clip[1] >= 587.0
                && i.clip[3] <= 691.0 && i.clip[3] - i.clip[1] > 30.0));
        let first_card = (839.0, 639.0);
        frame(&mut d, 1.5, first_card, 0);
        frame(&mut d, 1.6, first_card, MouseButtons::RIGHT);
        assert!(d.ui.popup_open_for(id2(id("dock-preview"), new)));
        frame(&mut d, 1.7, first_card, 0);
        let close = (900.0, 731.0);
        // Opened popup fits below this click: its third row is "Close".
        frame(&mut d, 1.8, close, MouseButtons::LEFT);
        frame(&mut d, 1.9, close, 0);
        frame(&mut d, 2.0, close, 0);
        assert!(d.windows.iter().any(|w| w.id == old && !w.closing));
        assert!(d.windows.iter().all(|w| w.id != new || w.closing));
    }

    #[test]
    fn right_click_near_bottom_does_not_dismiss_the_repositioned_menu() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        d.open(AppKind::Calculator, None);
        let icon = (912., 749.);
        frame(&mut d, 1.0, icon, 0);
        frame(&mut d, 1.1, icon, 0);
        frame(&mut d, 1.2, icon, MouseButtons::RIGHT);
        assert!(d.ui.popup_open_for(id2(id("dock"), id(AppKind::Calculator.key()))));
        frame(&mut d, 1.3, icon, 0);
        let outside = (400.0, 400.0);
        frame(&mut d, 1.4, outside, MouseButtons::LEFT);
        assert!(d.ui.popup.is_none());
    }

    #[test]
    fn changing_pins_in_html_invalidates_only_the_unrelated_manual_profile() {
        use AppKind::*;
        let mut port = crate::system::DemoSystem::boxed();
        port.write_file(PIN_FILE, b"orbita-dock-v1\neditor\nfiles\n").unwrap();
        let mut stock = Dock::default();
        stock.load(port.as_mut());
        assert_eq!(stock.pins, [About, Editor, Files]);
        let pins = [About, Files, Terminal];
        let mut custom = Dock::from_skin(&pins);
        custom.load(port.as_mut());
        assert_eq!(custom.pins, pins);
        assert!(custom.toggle_pin(Editor, port.as_mut()));
        let mut reopened = Dock::from_skin(&pins);
        reopened.load(port.as_mut());
        assert_eq!(reopened.pins, [About, Files, Terminal, Editor]);
        let mut other = Dock::from_skin(&[About, Terminal, Files]);
        other.load(port.as_mut());
        assert_eq!(other.pins, [About, Terminal, Files]);
        let mut stock = Dock::default();
        stock.load(port.as_mut());
        assert_eq!(stock.pins, AppKind::DOCK);
    }

    #[test]
    fn pinned_profile_round_trips_through_the_real_system_port() {
        let mut port = crate::system::DemoSystem::boxed();
        let mut a = Dock::new(&AppKind::DOCK, port.as_mut());
        assert!(a.toggle_pin(AppKind::Calculator, port.as_mut()));
        assert!(a.toggle_pin(AppKind::Files, port.as_mut()));
        let b = Dock::new(&AppKind::DOCK, port.as_mut());
        assert_eq!(b.pins, a.pins);
        assert!(!b.pins.contains(&AppKind::Files));
        assert!(b.pins.contains(&AppKind::Calculator));
    }

    #[test]
    fn drag_reorders_favorites_and_the_bottom_edge_holds_the_revealed_dock() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        let files = (470.,749.);
        let terminal = (606.,749.);
        frame(&mut d,1.,files,0);
        frame(&mut d,1.1,files,MouseButtons::LEFT);
        frame(&mut d,1.2,terminal,MouseButtons::LEFT);
        frame(&mut d,1.3,terminal,0);
        assert!(d.windows.is_empty());
        assert_eq!(d.dock.pins[3], AppKind::Files);
        let mut saved = Dock::default();
        saved.load(d.sys.as_mut());
        assert_eq!(saved.pins,d.dock.pins);
        assert!(!saved.move_pin(AppKind::About,2));
        assert!(!saved.move_pin(AppKind::Browser,0));
        let id = d.open(AppKind::Editor,None);
        d.toggle_maximize(id);
        frame(&mut d,2.,(80.,450.),0);
        assert!(!d.dock.revealed);
        frame(&mut d,2.1,(606.,799.),0);
        frame(&mut d,2.2,terminal,0);
        frame(&mut d,2.3,terminal,0);
        assert!(d.dock.revealed);
    }

    #[test]
    fn a_cascade_reserves_the_visible_dock_and_bottom_panel() {
        for (width, height) in [(1024, 700), (1280, 800), (1920, 1080)] {
            for bottom in [true, false] {
                let mut d = Desktop::new(crate::system::DemoSystem::boxed());
                d.settings.bottom = bottom;
                d.settings.dock_size = 64;
                d.frame(&crate::FrameInput { width, height, scale: 1., ..Default::default() });
                let area = d.ui.primary_screen();
                let end = area.bottom() - placement_inset(&d);
                for kind in [AppKind::Terminal, AppKind::Browser, AppKind::Files, AppKind::Editor, AppKind::Settings] {
                    d.open(kind, None);
                    let rect = d.windows.last().unwrap().rect;
                    assert!(rect.y >= d.work_area().y);
                    assert!(rect.bottom() <= end, "{width}x{height}: {rect:?} > {end}");
                }
            }
        }
    }

    #[test]
    fn opening_many_packages_keeps_every_close_button_reachable() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.frame(&crate::FrameInput { width: 1024, height: 700, scale: 1., ..Default::default() });
        for _ in 0..8 { d.open_native("calculator"); }
        assert!(d.windows.iter().all(|w| w.rect.right() <= 1024. && w.rect.bottom() <= 700.));
    }

    #[test]
    fn generic_sdk_windows_only_offer_close_and_never_leave_a_pin() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let wid = d.open_native("custom-app");
        let owner = id("dock-test");
        let kind = d.windows.last().unwrap().kind();
        launch_menu(&mut d, kind, Some(wid), owner);
        let actions = &d.dock.menu.as_ref().unwrap().1;
        assert!(matches!(actions.as_slice(), [MenuAction::Close(target)] if *target == wid));
        assert_eq!(d.ui.popup.as_ref().unwrap().items.len(), 1);
        d.dock.toggle_pin(kind, d.sys.as_mut());
        assert!(!d.dock.pins.contains(&kind));
        d.close(wid);
        assert!(groups(&d.dock.pins, d.windows.iter().filter(|w| !w.closing).map(|w| w.kind()))
            .iter().all(|&k| k != kind));
    }

    #[test]
    fn unrelated_elf_clients_have_stable_targets_and_independent_artwork() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let first = d.open_native_view("elf", true);
        let second = d.open_native_view("elf", true);
        let entries = |d: &Desktop| d.dock.entries(&d.windows).into_iter()
            .filter(|e| e.kind == AppKind::Native).collect::<Vec<_>>();
        let initial = entries(&d);
        assert_eq!(initial.len(), 2);
        assert_eq!((initial[0].window, initial[1].window), (Some(first), Some(second)));
        assert_ne!(initial[0].key(id("task")), initial[1].key(id("task")));
        let png = include_bytes!("../../../../assets/icons/tide/ui/camera.png");
        d.windows[0].icon = crate::view_updates::WindowIcon::parse(png);
        assert!(d.windows[0].icon.is_some() && d.windows[1].icon.is_none());
        open_or_toggle(&mut d, initial[0]);
        assert_eq!(d.focused, Some(first));
        open_or_toggle(&mut d, initial[0]);
        assert_eq!(d.focused, Some(second));
        assert_eq!(entries(&d), initial);
        d.close(first);
        assert_eq!(entries(&d), [initial[1]]);
        open_or_toggle(&mut d, initial[0]);
        assert_eq!(d.focused, Some(second));
    }

    #[test]
    fn card_fit_keeps_wide_and_portrait_pixels_inside_the_glass() {
        let area = Rect::new(10., 10., 200., 100.);
        for (shape, result) in [
            ((1920, 480), Rect::new(10., 35., 200., 50.)),
            ((480, 960), Rect::new(85., 10., 50., 100.)),
        ] {
            assert_eq!(frame_rect(area, shape), Some(result));
        }
        assert_eq!(frame_rect(area, (0, 2)), None);
    }

    #[test]
    fn sdk_windows_toggle_independently_under_their_own_icon() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let monitor = d.open_native("monitor");
        let calc = d.open_native("calculator");
        open_or_toggle(&mut d, AppKind::Monitor);
        assert_eq!(d.focused, Some(monitor));
        open_or_toggle(&mut d, AppKind::Monitor);
        assert!(d.windows.iter().find(|w| w.id == monitor).unwrap().minimized);
        assert_eq!(d.focused, Some(calc));
        open_or_toggle(&mut d, AppKind::Calculator);
        assert_eq!(d.focused, None);
        open_or_toggle(&mut d, AppKind::Monitor);
        assert_eq!(d.focused, Some(monitor));
        assert_eq!(d.windows.len(), 2);
    }

    #[test]
    fn parents_survive_new_instances_and_closing_does_not_toggle_the_wrong_window() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let old = d.open(AppKind::Calculator, None);
        let new = d.open(AppKind::Calculator, None);
        d.close(new);
        open_or_toggle(&mut d, AppKind::Calculator);
        assert_eq!(d.focused, None);
        assert!(d.windows.iter().find(|w| w.id == old).unwrap().minimized);
        open_or_toggle(&mut d, AppKind::Calculator);
        assert_eq!(d.focused, Some(old));
    }
}
