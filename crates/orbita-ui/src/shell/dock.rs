//! The dock projection of actual desktop windows, favorite applications and actions.

use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

use super::Desktop;
use crate::{
    anim::Ease,
    apps::AppKind,
    geom::{Rect, Vec2},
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

#[derive(Clone, Copy)]
enum MenuAction {
    Open(AppKind),
    TogglePin(AppKind),
    Close(u64),
}

pub(super) struct Dock {
    pins: Vec<AppKind>,
    hover: Option<AppKind>,
    hover_since: f64,
    menu: Option<(Id, Vec<MenuAction>)>,
    custom: bool,
}

impl Dock {
    pub(super) fn new(pins: &[AppKind], port: &mut dyn crate::system::SystemPort) -> Self {
        let mut dock = Self {
            pins: pins.to_vec(), hover: None, hover_since: 0.0,
            menu: None, custom: false,
        };
        dock.load(port);
        dock
    }

    pub(super) fn pins(&self) -> &[AppKind] {
        &self.pins
    }

    pub(super) fn apply_design(&mut self, defaults: &[AppKind], ui: &mut crate::ui::Ui) {
        if !self.custom {
            self.pins.clear();
            self.pins.extend_from_slice(defaults);
        }
        self.hover = None;
        if let Some((owner, _)) = self.menu.take() {
            if ui.popup_open_for(owner) { ui.popup = None; }
            ui.take_popup_result(owner);
        }
    }

    /// Loads one bounded and versioned profile. Bad or missing files keep defaults.
    fn load(&mut self, port: &mut dyn crate::system::SystemPort) {
        let Ok(raw) = port.read_file(PIN_FILE) else { return };
        if raw.len() > 256 { return }
        let Ok(raw) = str::from_utf8(&raw) else { return };
        let Some((version, keys)) = raw.split_once('\n') else { return };
        if version != "orbita-dock-v1" { return }
        self.pins = decode_pins(keys);
        self.custom = true;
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
        let mut profile = String::from("orbita-dock-v1\n");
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
            let kind = if kind == AppKind::Monitor { AppKind::Settings } else { kind };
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

fn open_or_toggle(d: &mut Desktop, kind: AppKind) {
    let found = d.windows.iter().rev().find(|w| w.kind() == kind && !w.closing)
        .map(|w| (w.id, w.minimized));
    match found {
        Some((wid, false)) if d.focused == Some(wid) => d.set_minimized(wid, true),
        Some((wid, _)) => d.set_minimized(wid, false),
        None if kind == AppKind::About => { d.toggle_launcher(); return; }
        None => { d.launch(kind, None); }
    }
    d.launcher.open = false;
}

fn launch_menu(d: &mut Desktop, kind: AppKind, recent: Option<u64>, owner: Id) {
    let mut actions = Vec::new();
    let mut items = Vec::new();
    // Native groups unrelated packages and has no stable launch or pin key.
    if kind != AppKind::Native {
        actions.push(MenuAction::Open(kind));
        items.push(MenuItem::new("Новое окно", Some(Icon::IPlus)));
        if kind != AppKind::About {
            let pinned = d.dock.pins.contains(&kind);
            items.push(MenuItem::new(if pinned { "Открепить от дока" } else { "Закрепить в доке" }, None));
            actions.push(MenuAction::TogglePin(kind));
        }
    }
    if let Some(wid) = recent {
        items.push(MenuItem::new("Закрыть окно", Some(Icon::IClose)).danger());
        actions.push(MenuAction::Close(wid));
    }
    if items.is_empty() { return; }
    d.ui.open_popup(owner, d.ui.mouse, 220.0, items);
    d.dock.menu = Some((owner, actions));
}

fn perform_menu(d: &mut Desktop) {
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

/// Shows actual window draw commands, normalizing them into each card.
/// For minimized windows without live content the card stays actionable.
fn thumbnails(d: &mut Desktop, dock: Rect, screen: Rect, kinds: &[AppKind], item: f32, gap: f32) {
    let Some(kind) = d.dock.hover else { return };
    if d.ui.popup.is_some() { return }
    let Some(index) = kinds.iter().position(|&k| k == kind) else { d.dock.hover = None; return };
    let running = d.windows.iter().rev().filter(|w| w.kind() == kind && !w.closing).count();
    if running == 0 { d.dock.hover = None; return }
    let count = running.min(MAX_CARDS);
    let cell = 152.0_f32.min((screen.w - 24.0).max(32.0) / count as f32);
    let panel_w = cell * count as f32 + 12.0;
    let anchor = dock.x + 14.0 + index as f32 * (item + gap) + item * 0.5;
    let panel_x = (anchor - panel_w * 0.5).max(4.0).min((screen.w - panel_w - 4.0).max(4.0));
    let panel = Rect::new(panel_x, dock.y - 124.0, panel_w, 114.0);
    let bridge = Rect::new(panel.x, panel.y, panel.w, dock.y - panel.y + 3.0);
    let own = Rect::new(anchor - item * 0.5, dock.y, item, dock.h);
    if !bridge.contains(d.ui.mouse) && !own.contains(d.ui.mouse) {
        d.dock.hover = None;
        return;
    }
    if d.ui.now - d.dock.hover_since < 0.25 {
        d.ui.anims.mark_active();
        return;
    }
    d.ui.layer(LAYER, bridge);
    let t = d.ui.theme;
    d.ui.p.rect_ex(panel, radius::LG.into(), Paint::Solid(t.surface_base),
        1.0, t.stroke_default);
    let mut clicked = None;
    let mut secondary = None;
    for (i, w) in d.windows.iter().rev().filter(|w| w.kind() == kind && !w.closing).take(count).enumerate() {
        let card = Rect::new(panel.x + 6.0 + cell * i as f32, panel.y + 6.0, cell - 6.0, panel.h - 12.0);
        let key = id2(id("dock-preview"), w.id);
        let resp = d.ui.interact(key, card);
        if resp.hovered { d.ui.cursor = CursorKind::Hand; }
        if resp.clicked { clicked = Some(w.id); }
        if resp.right_clicked { secondary = Some((key, w.id)); }
        let bg = if resp.hovered { t.accent_soft } else { t.surface_sunken };
        d.ui.p.rect(card, radius::SM, Paint::Solid(bg));
        let image = Rect::new(card.x + 4.0, card.y + 4.0, card.w - 8.0, card.h - 29.0);
        let painted = w.dock_source.as_ref().is_some_and(|source| {
            d.ui.p.replay_thumbnail(source.instances.clone(), source.physical, image)
        });
        if !painted {
            let size = 35.0;
            d.design.app_icon(&mut d.ui, d.settings.icon_style, kind, Rect::new(image.center().x - size * 0.5, image.center().y - size * 0.5, size, size), true);
        }
        let title = w.app.title_in(d.settings.language);
        let label = if w.minimized { format!("↘ {title}") } else { title };
        let label_rect = Rect::new(card.x + 5.0, image.bottom() + 1.0, card.w - 10.0, 24.0);
        d.ui.push_clip(label_rect, 0.0);
        d.ui.p.text_in(label_rect, &text::LABEL_SM, &label, t.ink, 0.5);
        d.ui.pop_clip();
    }
    if let Some(wid) = clicked { d.set_minimized(wid, false); }
    if let Some((owner, wid)) = secondary { launch_menu(d, kind, Some(wid), owner); }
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
pub(super) fn draw(d: &mut Desktop) {
    perform_menu(d);
    let screen = d.ui.screen();
    let t = d.ui.theme;
    let mut kinds = groups(&d.dock.pins, d.windows.iter().filter(|w| !w.closing).map(|w| w.kind()));
    let pinned = d.dock.pins.len();
    kinds[pinned..].sort_by_key(|k| k.key());
    let n = kinds.len() as f32;
    let gap = d.design.dock_gap.min(((screen.w - 36.0) / (n * 3.)).max(0.));
    let item = d.design.dock_size.min(((screen.w - 36.0 - (n - 1.0) * gap) / n).max(12.0));
    let w = n * item + (n - 1.0) * gap + 28.0;
    let h = item + 20.0;
    let hide = d.focused_index().map(|i| d.windows[i].maximized && !d.windows[i].minimized).unwrap_or(false);
    let near_bottom = d.ui.mouse.y > screen.h - 12.0;
    let hidden = d.ui.anim(id("dock-hide"), if hide && !near_bottom && d.dock.hover.is_none() && d.dock.menu.is_none() { 1.0 } else { 0.0 }, motion::BASE, Ease::Out);
    let rise = d.ui.anim(id("dock-rise"), 1.0, motion::SLOW, Ease::Out);
    let margin = d.design.dock_margin;
    let y = screen.h - h - margin + (1.0 - rise) * 24.0 + hidden * (h + margin + 16.);
    let r = Rect::new((screen.w - w) * 0.5, y, w, h);
    d.ui.layer(LAYER, r.inset(-8.0));
    d.ui.p.push_opacity(rise);
    let style = d.ui.layer_style();
    let shadows = d.ui.menu_shadow();
    d.ui.p.glass(r, d.design.dock_radius.min(h * 0.5), &style, &shadows);
    let over = d.ui.hovering(r.inset(-4.0));
    for (i, &kind) in kinds.iter().enumerate() {
        let cell = Rect::new(r.x + 14.0 + i as f32 * (item + gap), r.y + 10.0, item, item);
        let key = id2(id("dock"), id(kind.key()));
        let resp = d.ui.interact(key, cell);
        let dist = math::abs(d.ui.mouse.x - cell.center().x) / (item + gap);
        let target = if over { magnification(dist) } else { 0.0 };
        let m = d.ui.anim(id2(key, 1), target, d.design.dock_duration, Ease::Out);
        let size = item * (1.0 + 0.16 * m);
        let ic = Rect::new(cell.center().x - size * 0.5, cell.bottom() - size - d.design.dock_lift * m, size, size);
        let press = d.ui.hover_t(id2(key, 2), resp.down);
        d.ui.p.push_transform(ic.center(), 1.0 - 0.06 * press, Vec2::ZERO);
        d.design.app_icon(&mut d.ui, d.settings.icon_style, kind, ic, true);
        d.ui.p.pop_transform();
        let mut windows = d.windows.iter().rev().filter(|w| w.kind() == kind && !w.closing);
        let recent = windows.next().map(|w| w.id);
        let running = recent.into_iter().count() + windows.count();
        if running > 0 {
            let selected = d.focused_index().is_some_and(|i| {
                let w = &d.windows[i];
                !w.closing && !w.minimized && w.kind() == kind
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
                d.ui.show_tooltip(kind.title_in(d.settings.language), ic);
            } else if d.dock.hover != Some(kind) {
                d.dock.hover = Some(kind);
                d.dock.hover_since = d.ui.now;
            }
        }
        if resp.clicked { open_or_toggle(d, kind); }
        if resp.right_clicked { launch_menu(d, kind, recent, key); }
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
            mouse: Some(Vec2::new(at.0, at.1)),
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
        let icon = (802.0, 754.0);
        frame(&mut d, 1.0, icon, 0);
        frame(&mut d, 1.1, icon, 0);
        frame(&mut d, 1.4, icon, 0);
        let frame_before = d.ui.p.frame();
        // The card contains glyphs replayed into a bounded rectangle well
        // above the icon; an icon-only control would emit no glyph there.
        assert!(frame_before.instances.iter().any(|i|
            i.params[0] == crate::gfx::Kind::Glyph as u32 as f32
                && i.clip[0] > 640.0 && i.clip[2] < 950.0 && i.clip[1] >= 598.0
                && i.clip[3] <= 701.0 && i.clip[3] - i.clip[1] > 30.0));
        let first_card = (729.0, 649.0);
        frame(&mut d, 1.5, first_card, 0);
        frame(&mut d, 1.6, first_card, MouseButtons::RIGHT);
        assert!(d.ui.popup_open_for(id2(id("dock-preview"), new)));
        frame(&mut d, 1.7, first_card, 0);
        let close = (790.0, 741.0);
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
        let icon = (802.0, 754.0);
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
