//! Per-node motion and measured text are discarded with the scene.
use super::{AppCx, Node};
use alloc::string::String;
use crate::{
    Color, Rect, Vec2,
    anim::{Ease, Tween},
    gfx::{Paint, Painter, text::Face},
    tokens::{text, TextStyle},
    ui::{CursorKind, Ui},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Overflow { Ellipsis, Tail, Shrink }

pub(super) struct State {
    hover: Tween,
    press: Tween,
    pop: Tween,
    measured: Option<(f32, bool)>,
    shortened: Option<String>,
    advance: f32,
    size: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            hover: Tween::fixed(0.), press: Tween::fixed(0.), pop: Tween::fixed(1.),
            measured: None, shortened: None, advance: 0.,
            size: 0.,
        }
    }
}

impl State {
    fn text(&mut self, p: &mut Painter, rect: Rect, style: &TextStyle,
            label: &str, color: Color, align: f32, english: bool, overflow: Overflow) {
        if rect.is_empty() { return; }
        let mut style = *style;
        if self.measured != Some((rect.w, english)) {
            self.measured = Some((rect.w, english));
            self.advance = p.measure(&style, label);
            self.shortened = None;
            if self.advance > rect.w && overflow == Overflow::Shrink {
                style.size = (style.size * rect.w / self.advance * 0.98).max(8.).min(style.size);
                self.advance = p.measure(&style, label);
            }
            self.size = style.size;
            if self.advance > rect.w {
                let short = if overflow == Overflow::Tail {
                    let mut suffix = "";
                    for (i, _) in label.char_indices().rev() {
                        if p.measure(&style, &label[i..]) > rect.w { break; }
                        suffix = &label[i..];
                    }
                    String::from(suffix)
                } else { p.ellipsize(&style, label, rect.w) };
                self.advance = p.measure(&style, &short);
                self.shortened = Some(short);
            }
        }
        if self.advance > rect.w { return; }
        let pos = Vec2::new(rect.x + (rect.w - self.advance) * align, rect.y + (rect.h - style.line) * 0.5);
        style.size = self.size;
        p.text(pos, &style, self.shortened.as_deref().unwrap_or(label), color);
    }
}

fn animate(ui: &mut Ui, track: &mut Tween, on: bool, duration: f32, ease: Ease) -> f32 {
    let target = if on { 1. } else { 0. };
    if duration <= 0. || !ui.look.animations {
        *track = Tween::fixed(target);
        return target;
    }
    track.retarget(target, ui.now, duration, ease);
    if !track.done(ui.now) { ui.anims.mark_active(); }
    track.value(ui.now)
}

pub(super) fn draw_node(cx: &mut AppCx, n: &mut Node, r: Rect, focused: bool) -> Option<u64> {
    // Distinguish action changes between press and release on a live edit.
    let key = crate::ui::id2(cx.id(&n.id), n.action.unwrap_or(0));
    let ui = &mut cx.ui;
    let mut bg = n.bg.map_or(Color::TRANSPARENT, |c| c.resolve(&ui.theme));
    let mut clicked = None;
    let mut hovered = false;
    if n.active { bg = ui.theme.accent_soft; }
    if !n.enabled { ui.p.push_opacity(0.42); }
    let radius = n.radius.min(r.w.min(r.h) * 0.5);
    if let Some(code) = n.action.filter(|_| n.enabled) {
        let resp = ui.interact(key, r);
        hovered = resp.hovered;
        if resp.clicked { clicked = Some(code); }
        if resp.hovered { ui.cursor = CursorKind::Hand; }
        let hover = animate(ui, &mut n.paint.hover, resp.hovered, n.duration, Ease::Soft);
        let press = animate(ui, &mut n.paint.press, resp.down && resp.hovered, n.duration * 0.55, Ease::Out);
        bg = bg.mix(Color::WHITE, 0.10 * hover).mix(Color::BLACK, 0.16 * press);
        ui.p.push_transform(r.center(), 1.0 + 0.012 * hover - 0.028 * press, Vec2::ZERO);
    }
    if let Some(icon) = n.icon {
        if bg.a > 0. { ui.p.rect(r, radius, Paint::Solid(bg)); }
        let size = n.size.min(r.w).min(r.h);
        let color = n.color.map_or(ui.theme.ink, |c| c.resolve(&ui.theme));
        let en = cx.settings.language == orbita_abi::appearance::Language::English;
        let label = if en { n.english.as_deref().unwrap_or(&n.label) } else { &n.label };
        if n.sidebar && r.w > size + n.padding * 2. + 26. {
            let (left, right) = r.inset_xy(n.padding, 0.).split_left(size + 8.);
            ui.icon(icon, left.center_box(size, size), color);
            let style = TextStyle { size, line: r.h, ..text::LABEL_MD };
            if n.changed { n.paint.measured = None; n.changed = false; }
            n.paint.text(&mut ui.p, right, &style, label, color, 0., en, n.overflow);
        } else {
            ui.icon(icon, r.center_box(size, size), color);
            if hovered && !label.is_empty() { ui.show_tooltip(label, r); }
        }
    } else if let Some(source) = &n.image {
        // Both backends accept small physical previews. Keep the largest
        // supported image centered even after maximizing or increasing DPI.
        let fallback = if bg.a > 0. { bg } else { ui.theme.surface_sunken };
        let mut bounds = r;
        if n.contain {
            let (w, h) = source.1.dimensions();
            let fit = (r.w / w as f32).min(r.h / h as f32);
            bounds = r.center_box(w as f32 * fit, h as f32 * fit);
        }
        let pixels = ui.p.map_rect(bounds);
        let scale = (382. / pixels.w).min(238. / pixels.h).min(1.);
        let card = bounds.scale_about(bounds.center(), scale);
        if card != r && bg.a > 0. { ui.p.rect(r, radius, Paint::Solid(bg)); }
        ui.p.bitmap_card(card, radius, fallback, || Some(source.clone()));
    } else {
        if bg.a > 0. { ui.p.rect(r, radius, Paint::Solid(bg)); }
        let mut style = text::LABEL_SM;
        style.size = n.size.min(r.h);
        style.line = r.h;
        if n.mono { style.face = Face::Mono400; }
        if n.changed {
            n.paint.pop = Tween::fixed(0.);
            n.paint.measured = None;
            n.changed = false;
        }
        let pop = animate(ui, &mut n.paint.pop, true, n.duration, Ease::Out);
        let color = n.color.map_or(ui.theme.ink, |c| c.resolve(&ui.theme)).mix(ui.theme.accent, (1.0 - pop) * 0.85);
        let tr = r.inset_xy(n.padding, 0.);
        let english = cx.settings.language == orbita_abi::appearance::Language::English;
        let label = if english { n.english.as_deref().unwrap_or(&n.label) } else { &n.label };
        if pop < 1. { ui.p.push_transform(tr.center(), 0.97 + 0.03 * pop, Vec2::ZERO); }
        n.paint.text(&mut ui.p, tr, &style, label, color, n.align, english, n.overflow);
        if pop < 1. { ui.p.pop_transform(); }
    }
    if n.action.is_some() && n.enabled { ui.p.pop_transform(); }
    if focused && n.enabled { ui.focus_ring(r, radius, 1.); }
    if !n.enabled { ui.p.pop_opacity(); }
    clicked
}
