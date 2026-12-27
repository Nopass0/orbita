//! Per-node motion and measured text are discarded with the scene.
use super::{AppCx, Node};
use alloc::string::String;
use crate::{
    Color, Rect, Vec2,
    anim::{Ease, Tween},
    gfx::Paint,
    icons::Icon,
    tokens::{text, TextStyle},
    ui::{CursorKind, Ui},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Overflow { Ellipsis, Tail, Shrink }

pub(super) struct State {
    hover: Tween,
    press: Tween,
    selected: Tween,
    pop: Tween,
    progress: Tween,
    measured: Option<(f32, f32, bool)>,
    shortened: Option<String>,
    advance: f32,
    size: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            hover: Tween::fixed(0.), press: Tween::fixed(0.), pop: Tween::fixed(1.),
            selected: Tween::fixed(0.),
            progress: Tween::fixed(0.), measured: None, shortened: None, advance: 0.,
            size: 0.,
        }
    }
}

impl State {
    fn text(&mut self, ui: &mut Ui, rect: Rect, style: &TextStyle,
            label: &str, color: Color, align: f32, english: bool, overflow: Overflow,
            leading: Option<(Icon, Color)>) {
        if rect.is_empty() { return; }
        let p = &mut ui.p;
        let mut style = *style;
        // A row may grow vertically at fixed width. Cache the requested
        // size (before optional text fitting), not the previous output size.
        let key = (rect.w, style.size, english);
        if self.measured != Some(key) {
            self.measured = Some(key);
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
        style.size = self.size;
        // A decorative icon must never force a label to truncate. Align the
        // complete group as a unit and drop just the icon on narrow controls.
        let side = (style.size + 2.).min(18.).min(rect.h - 2.);
        let lead = leading.filter(|_| !label.is_empty() && side >= 8. &&
            self.shortened.is_none() && self.advance + side + 6. <= rect.w);
        let extra = if lead.is_some() { side + 6. } else { 0. };
        let x = rect.x + (rect.w - self.advance - extra) * align;
        if let Some((icon, tint)) = lead {
            ui.icon(icon, Rect::new(x, rect.center().y - side * 0.5, side, side), tint);
        }
        let pos = Vec2::new(x + extra, rect.y + (rect.h - style.line) * 0.5);
        ui.p.text(pos, &style, self.shortened.as_deref().unwrap_or(label), color);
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
    let binding = n.action.unwrap_or(0) | (n.double_action.unwrap_or(0) << 8)
        | (u64::from(n.frame_input) << 16);
    let key = crate::ui::id2(cx.id(&n.id), binding);
    let ui = &mut cx.ui;
    let mut bg = n.bg.map_or(Color::TRANSPARENT, |c| c.resolve(&ui.theme));
    let mut clicked = None;
    let mut hovered = false;
    let selected = if n.sidebar || n.titlebar {
        animate(ui, &mut n.paint.selected, n.active, n.duration, Ease::Soft)
    } else if n.active { 1. } else { 0. };
    if selected > 0. {
        bg = if bg.a == 0. { ui.theme.accent_soft.fade(selected) }
            else { bg.mix(ui.theme.accent_soft, selected) };
    }
    if !n.enabled { ui.p.push_opacity(0.42); }
    let radius = n.radius.min(r.w.min(r.h) * 0.5);
    let mut hover = 0.;
    let mut press = 0.;
    let tint = |c: Color, ink: Color, hover: f32, press: f32| {
        let highlight = if c.a < 0.5 || c.r + c.g + c.b > 2.4 { ink } else { Color::WHITE };
        c.mix(highlight, 0.10 * hover).mix(Color::BLACK, 0.16 * press)
    };
    let interactive = (n.action.is_some() || n.popup) && n.enabled && n.double_action.is_none();
    let button_motion = interactive && n.tag == "button";
    let mut scrub = None;
    if interactive {
        let resp = ui.interact(key, r);
        hovered = resp.hovered;
        // Zero is reserved for a local popup button, consumed by context::State.
        if n.tag == "progress" && ui.active == Some(key) {
            // Snapshot only the final position for the process. Seeking while
            // moving would flood the decoder and repeatedly flush its audio.
            if ui.input.pressed(crate::Key::Escape) {
                ui.active = None;
            } else {
                let offset = (ui.mouse.x - r.x).max(0.);
                let fraction = if offset < 1. { 0. } else if offset >= r.w - 1. { 1. }
                    else { offset / r.w };
                scrub = Some(fraction);
                if ui.left_released() {
                    clicked = n.action.and_then(|code| orbita_abi::view_action::progress(
                        code, (fraction * 1000. + 0.5) as u16));
                }
            }
        } else if resp.clicked {
            clicked = Some(n.action.unwrap_or(0));
        }
        if resp.hovered || scrub.is_some() { ui.cursor = CursorKind::Hand; }
        if button_motion {
            hover = animate(ui, &mut n.paint.hover, resp.hovered, n.duration, Ease::Soft);
            press = animate(ui, &mut n.paint.press, resp.down && resp.hovered, n.duration * 0.55, Ease::Out);
            bg = tint(bg, ui.theme.ink, hover, press);
            let lift = if n.duration > 0. && ui.look.animations { press - 0.7 * hover } else { 0. };
            ui.p.push_transform(r.center(), 1.0 + 0.008 * hover - 0.035 * press, Vec2::new(0., lift));
        }
    }
    if matches!(n.tag, "button" | "p" | "h1") {
        if let Some((angle, end)) = n.decor.gradient {
            let end = tint(end.resolve(&ui.theme), ui.theme.ink, hover, press);
            ui.p.rect(r, radius, Paint::linear(angle, bg, end));
        } else if bg.a > 0. { ui.p.rect(r, radius, Paint::Solid(bg)); }
        if let Some(border) = n.decor.border {
            ui.p.stroke_rect(r, radius, 1., border.resolve(&ui.theme).mix(ui.theme.accent_line, 0.55 * hover));
        }
    }
    if n.tag == "progress" {
        // Preserve the full layout box as an easy pointer target.
        let line = r.center_box(r.w, (r.h * 0.34).max(1.).min(r.h));
        let rounding = radius.min(line.h * 0.5);
        ui.p.rect(line, rounding, Paint::Solid(bg));
        let value = n.label.parse::<u16>().unwrap_or(0).min(1000) as f32 / 1000.;
        let duration = if ui.look.animations { n.duration } else { 0. };
        if let Some(fraction) = scrub {
            n.paint.progress = Tween::fixed(fraction);
        } else {
            n.paint.progress.retarget(value, ui.now, duration, Ease::Soft);
        }
        if !n.paint.progress.done(ui.now) { ui.anims.mark_active(); }
        let filled = r.w * n.paint.progress.value(ui.now).clamp(0., 1.);
        let color = n.color.map_or(ui.theme.accent, |c| c.resolve(&ui.theme));
        if filled > 0. {
            ui.p.rect(Rect::new(line.x, line.y, filled, line.h), rounding, Paint::Solid(color));
        }
        if n.action.is_some() {
            let d = r.h.min(r.w).min(14.);
            let x = r.x + (filled - d * 0.5).clamp(0., (r.w - d).max(0.));
            ui.p.rect(Rect::new(x, r.y + (r.h - d) * 0.5, d, d), d * 0.5, Paint::Solid(color));
        }
    } else if let Some(icon) = n.icon {
        let size = n.size.min(r.w).min(r.h);
        let color = n.color.map_or(ui.theme.ink, |c| c.resolve(&ui.theme));
        let accent = n.decor.icon_color.map_or(color, |c| c.resolve(&ui.theme)).mix(ui.theme.accent_text, selected);
        let en = cx.settings.language == orbita_abi::appearance::Language::English;
        let label = if en { n.english.as_deref().unwrap_or(&n.label) } else { &n.label };
        if n.sidebar && r.w > size + n.padding * 2. + 26. {
            let (left, right) = r.inset_xy(n.padding, 0.).split_left(size + 8.);
            ui.icon(icon, left.center_box(size, size), accent);
            let style = TextStyle { size, line: r.h, face: n.decor.face(n.mono), ..text::LABEL_MD };
            if n.changed { n.paint.measured = None; n.changed = false; }
            n.paint.text(ui, right, &style, label, color, 0., en, n.overflow, None);
        } else {
            ui.icon(icon, r.center_box(size, size), accent);
            if hovered && !label.is_empty() { ui.show_tooltip(label, r); }
        }
    } else if let Some(source) = &n.image {
        // Centre media inside the physical bounds of the active backend.
        let fallback = if bg.a > 0. { bg } else { ui.theme.surface_sunken };
        let mut bounds = r;
        if n.contain {
            let (w, h) = source.1.dimensions();
            let fit = (r.w / w as f32).min(r.h / h as f32);
            bounds = r.center_box(w as f32 * fit, h as f32 * fit);
        }
        let pixels = ui.p.map_rect(bounds);
        let scale = if n.tag == "video" {
            if n.changed { n.paint.pop = Tween::fixed(0.); n.changed = false; }
            let pop = animate(ui, &mut n.paint.pop, true, n.duration, Ease::Out);
            (2044. / pixels.w).min(2044. / pixels.h).min(1.) * (0.975 + 0.025 * pop)
        } else {
            (382. / pixels.w).min(238. / pixels.h).min(1.)
        };
        let card = bounds.scale_about(bounds.center(), scale);
        if n.frame_input && cx.focused && ui.popup.is_none() && n.enabled
            && !card.is_empty() && ui.interact(key, card).clicked
        {
            // Use the final animated, backend-limited card. Letterbox bars
            // and row padding never generate input, including during resize.
            let (w, h) = source.1.dimensions();
            let x = (ui.mouse.x - card.x) * w as f32 / card.w;
            let y = (ui.mouse.y - card.y) * h as f32 / card.h;
            if (0.0..w as f32).contains(&x) && (0.0..h as f32).contains(&y) {
                clicked = orbita_abi::view_action::frame_click(x as u16, y as u16);
            }
        }
        if n.enabled && let Some(code) = n.double_action {
            let response = ui.interact(key, card);
            if response.double_clicked { clicked = Some(code); }
            if response.hovered { ui.cursor = CursorKind::Hand; }
        }
        if card != r && bg.a > 0. { ui.p.rect(r, radius, Paint::Solid(bg)); }
        if n.frame_input {
            // OV02 validates a single, unpadded, zero-radius contain
            // surface. Keep a stable owner across resize and frame swaps.
            // The software path can skip the covered background and VirGL
            // can reuse a source-sized slot when the viewport changes.
            ui.p.window_frame(key, card, source.0, &source.1, n.change);
        } else if n.tag == "video" {
            ui.p.media_card(card, radius, fallback, source.clone());
        } else {
            ui.p.bitmap_card(card, radius, fallback, || Some(source.clone()));
        }
    } else {
        let mut style = text::LABEL_SM;
        style.size = n.size.min(r.h);
        style.line = r.h;
        style.face = n.decor.face(n.mono);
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
        if pop < 1. {
            ui.p.push_transform(tr.center(), 0.98 + 0.02 * pop, Vec2::new(0., (1. - pop) * 2.));
        }
        let leading = n.decor.leading.map(|i| (i, n.decor.icon_color.map_or(color, |c| c.resolve(&ui.theme))));
        n.paint.text(ui, tr, &style, label, color, n.align, english, n.overflow, leading);
        if pop < 1. { ui.p.pop_transform(); }
    }
    if button_motion { ui.p.pop_transform(); }
    if focused && n.enabled { ui.focus_ring(r, radius, 1.); }
    if !n.enabled { ui.p.pop_opacity(); }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameInput, gfx::text::Face, shell::Settings, tokens::{DARK, LIGHT}};
    use orbita_abi::appearance::Language;

    #[test]
    fn animated_tab_restores_its_measured_font_after_a_short_first_frame() {
        let mut tab = Node::new("elements", "button", None);
        tab.label = "Элементы".into();
        tab.size = 13.;
        let mut ui = Ui::new();
        for (height, size) in [(2., 2.), (28., 13.), (8., 8.), (28., 13.)] {
            ui.begin(&FrameInput { width: 320, height: 120, scale: 1., ..Default::default() });
            draw_node(&mut AppCx {
                ui: &mut ui, settings: &mut Settings::default(), requests: &mut alloc::vec::Vec::new(),
                focused: true, wid: 1, sys: &mut crate::system::NullSystem, stats: &Default::default(),
            }, &mut tab, Rect::new(0., 0., 122., height), false);
            ui.end();
            assert_eq!(tab.paint.size, size);
            assert_eq!(tab.paint.advance, ui.p.measure(&TextStyle {
                size, face: tab.decor.face(false), ..text::LABEL_SM
            }, &tab.label));
        }
    }

    #[test]
    fn optional_icons_yield_to_bilingual_labels_and_do_not_move_hit_targets() {
        let mut ui = Ui::new();
        let mut button = Node::new("action", "button", None);
        button.label = "Сохранить".into();
        button.english = Some("Save".into());
        button.action = Some(7);
        let nodes = core::slice::from_mut(&mut button);
        super::super::style::apply(
            "button { font-size: 13px; font-weight: 600; transition-duration: 140ms;
             background: linear-gradient(110deg, var(--accent-soft), var(--surface-raised));
             border-color: var(--stroke-subtle); icon-color: var(--accent-text); }",
            nodes, &[],
        ).unwrap();
        assert_eq!(button.decor.face(false), Face::Sans600);
        assert_eq!(button.decor.face(true), Face::Mono700);
        let (_, end) = button.decor.gradient.unwrap();
        assert_ne!(end.resolve(&DARK), end.resolve(&LIGHT));
        for (theme, language, label) in [(DARK, Language::Russian, "Сохранить"), (LIGHT, Language::English, "Save")] {
            ui.theme = theme;
            let width = ui.p.measure(&TextStyle { size: 13., face: Face::Sans600, ..text::LABEL_SM }, label) + 2.;
            for (w, fits) in [(width, false), (width + 32., true)] {
                let before = Rect::new(10., 10., w, 32.);
                button.rect = before;
                let mut counts = [0; 2];
                for (i, icon) in [None, Some(Icon::IDownload)].into_iter().enumerate() {
                    ui.begin(&FrameInput { width: 320, height: 120, scale: 1., ..Default::default() });
                    button.decor.leading = icon;
                    let mut settings = Settings { language, ..Default::default() };
                    draw_node(&mut AppCx {
                        ui: &mut ui, settings: &mut settings, requests: &mut alloc::vec::Vec::new(),
                        focused: false, wid: 1, sys: &mut crate::system::NullSystem, stats: &Default::default(),
                    }, &mut button, before, false);
                    ui.end();
                    assert!(button.paint.shortened.is_none());
                    assert_eq!(button.rect, before);
                    counts[i] = ui.p.instance_count();
                }
                assert_eq!(counts[1] > counts[0], fits);
            }
        }
    }

    #[test]
    fn control_overlay_is_visible_in_both_themes() {
        let mut button = Node::new("action", "button", None);
        super::super::style::apply(
            "button { background: var(--surface-overlay); }", core::slice::from_mut(&mut button), &[],
        ).unwrap();
        for theme in [DARK, LIGHT] {
            assert_ne!(button.bg.unwrap().resolve(&theme), theme.surface_base);
        }
    }

    #[test]
    fn decoration_parsing_rejects_bad_weights_angles_icons_and_unbound_tokens() {
        let mut button = Node::new("action", "button", None);
        for invalid in [
            "font-weight: 550", "background: linear-gradient(361deg, #ffffff, #000000)",
            "background: linear-gradient(90deg, #ffffff)", "icon: missing",
            "icon-color: var(--unknown)", "border-color: var(--unknown)",
        ] {
            assert!(super::super::style::apply(
                &alloc::format!("button {{ {invalid}; }}"), core::slice::from_mut(&mut button), &[],
            ).is_none(), "{invalid}");
        }
    }
}
