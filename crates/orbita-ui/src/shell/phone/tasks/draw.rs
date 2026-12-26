use super::*;
use alloc::sync::Arc;

impl Desktop {
    pub(super) fn draw_cards(&mut self, tasks: &Tasks, layout: Layout, phase: f32) {
        let total = live(&self.windows).count();
        if total == 0 {
            return;
        }
        let position = tasks.motion.position;
        let close = tasks
            .motion
            .moving_card()
            .and_then(|id| live(&self.windows).position(|w| w.id == id));
        let ui = &mut self.ui;
        let lang = self.settings.language;
        let pane = layout.area;
        let fog = Color::rgb_hex(0x08142f).fade(0.21 * phase);
        let fade = (pane.h * 0.12).min(88.);
        ui.p.rect(
            Rect { h: fade, ..pane },
            0.,
            Paint::linear(180., fog.fade(0.), fog),
        );
        ui.p.rect(pane.inset_xy(0., fade), 0., Paint::Solid(fog));
        ui.p.rect(
            Rect {
                y: pane.bottom() - fade,
                h: fade,
                ..pane
            },
            0.,
            Paint::linear(180., fog, fog.fade(0.)),
        );

        for (i, window) in live(&self.windows).enumerate() {
            let (side, up) = tasks.motion.geometry(window.id, i, close, total);
            let target = layout.card_at(side, up);
            let mut radius = layout.radius;
            let mut alpha = phase;
            let mut rect = target;
            if let Some((_, start)) = tasks.lifted.filter(|s| s.0 == window.id) {
                // Match the held app's center and corner in screen pixels.
                let origin = pane
                    .scale_about(pane.center(), start.scale)
                    .translate(start.offset);
                rect = origin.lerp(&target, phase);
                radius = math::lerp(start.corner * start.scale, radius, phase);
                if tasks.surfaces.get(window.id).is_some() {
                    alpha = 1.;
                }
            } else {
                let k = 1. - phase;
                rect = rect
                    .scale_about(rect.center(), 1. - 0.115 * k)
                    .translate(Vec2::new(side * pane.w * 0.14 * k, layout.card.h * 0.14 * k));
            }
            if rect.right() < pane.x - 34. || rect.x > pane.right() + 34. || rect.bottom() < pane.y - 30. {
                continue;
            }
            let away = ((-up / layout.card.h.max(1.) - 0.18) * 1.18).clamp(0., 1.);
            let opacity = alpha * (1. - away) * (1. - 0.13 * side.abs().min(1.));
            if opacity <= 0.001 {
                continue;
            }
            let kind = window.app.kind();
            ui.p.push_opacity(opacity);
            ui.p.shadow(
                rect,
                radius,
                Shadow::new(0., 7., 22., 0., Color::rgb_hex(0x000725).fade(0.22)),
            );
            if let Some(image) = tasks.surfaces.get(window.id) {
                let (width, height) = image.dimensions();
                let scale = (rect.w / width as f32).min(rect.h / height as f32);
                let mut surface = rect.center_box(width as f32 * scale, height as f32 * scale);
                // Aspect drift up to one source pixel is rounding. Keyboard
                // and rotation changes instead get a centered letterbox.
                if rect.w - surface.w <= scale && rect.h - surface.h <= scale {
                    surface = rect;
                } else {
                    ui.p.rect(rect, radius, Paint::Solid(ui.theme.surface_base));
                }
                ui.p.push_clip(rect, radius);
                ui.p.bitmap_card(surface, radius, ui.theme.surface_base, || {
                    Some((Arc::as_ptr(image) as usize, image.clone()))
                });
                ui.p.pop_clip();
            } else {
                let t = ui.theme;
                ui.p.rect(
                    rect,
                    radius,
                    Paint::linear(175., t.surface_raised.mix(t.accent_text, 0.1), t.surface_base),
                );
                let size = rect.w.min(rect.h).min(226.) * 0.34;
                crate::apps::draw_app_icon(ui, kind, rect.center_box(size, size), false);
                if rect.h > size + 96. {
                    let label = Rect::new(
                        rect.x + 12.,
                        rect.center().y + size * 0.5 + 15.,
                        rect.w - 24.,
                        22.,
                    );
                    let caption = lang.text("Без предпросмотра", "No preview");
                    let title = ui.p.ellipsize(&text::LABEL_MD, caption, label.w);
                    ui.p.text_in(label, &text::LABEL_MD, &title, t.ink_muted, 0.5);
                }
            }
            ui.p.stroke_rect(rect, radius, 1., Color::WHITE.fade(0.24));
            ui.p.push_opacity(phase);
            let header = layout.header(rect);
            if let Some(slot) = layout.slots.header_cell(header, 0) {
                let size = slot.h.min(slot.w) * 0.71;
                crate::apps::draw_app_icon(ui, kind, slot.center_box(size, size), false);
            }
            if let Some(slot) = layout.slots.header_cell(header, 1) {
                let title =
                    ui.p.ellipsize(&text::TITLE_MD, ui.locale.app(kind, lang), (slot.w - 6.).max(0.));
                let width = ui.p.measure(&text::TITLE_MD, &title);
                let label = Rect::new(slot.x + 3., slot.y, width, slot.h);
                chrome::wallpaper_label(ui, label, &text::TITLE_MD, &title);
            }
            if let Some(close) = layout.close(rect)
                && side.abs() < 0.5
            {
                ui.p.push_opacity(1. - math::smoothstep(0.12, 0.5, side.abs()));
                let side = (header.h * 0.58).min(26.);
                let button = close.center_box(side, side);
                let hovered = close.contains(ui.mouse);
                let hover = ui.anim(
                    id2(id("recent-close"), window.id),
                    if hovered { 1. } else { 0. },
                    if ui.look.animations { motion::FAST } else { 0. },
                    Ease::Out,
                );
                ui.p.rect(
                    button,
                    side * 0.5,
                    Paint::Solid(Color::rgb_hex(0x101526).fade(0.39 + hover * 0.23)),
                );
                ui.p.stroke_rect(button, side * 0.5, 1., Color::WHITE.fade(0.24));
                ui.icon(Icon::IClose, button.center_box(13., 13.), Color::WHITE);
                ui.p.pop_opacity();
            }
            ui.p.pop_opacity();
            ui.p.pop_opacity();
        }

        let space = pane.bottom() - layout.card.bottom();
        if space < 26. || phase <= 0.01 {
            return;
        }
        ui.p.push_opacity(phase);
        let count = total.min(7);
        let first = (math::round(position) as usize)
            .saturating_sub(3)
            .min(total - count);
        let width = 30. + (count as f32 - 1.) * 15.;
        let (pages, help) = layout.slots.footer(space, pane.w, total);
        if let Some(dy) = pages {
            let y = layout.card.bottom() + dy;
            let base = Rect::new(pane.center().x - width / 2., y - 12., width, 24.);
            ui.p.rect(base, 12., Paint::Solid(Color::rgb_hex(0x081327).fade(0.38)));
            ui.p.stroke_rect(base, 12., 1., Color::WHITE.fade(0.16));
            for n in 0..count {
                let at = first + n;
                let alpha = 1. - (position - at as f32).abs().min(1.);
                let diameter = if n == 0 && first > 0 || n == count - 1 && at + 1 < total {
                    4.
                } else {
                    6.
                };
                let w = diameter + 4. * alpha;
                let center = base.x + 15. + 15. * n as f32;
                ui.p.rect(
                    Rect::new(center - w * 0.5, y - diameter * 0.5, w, diameter),
                    diameter * 0.5,
                    Paint::Solid(Color::WHITE.fade(0.46 + 0.54 * alpha)),
                );
            }
        }
        if let Some(dy) = help {
            let hint = lang.text("Смахните вверх, чтобы закрыть", "Swipe up to close");
            let label = Rect::new(pane.x, layout.card.bottom() + dy - 11., pane.w, 23.);
            chrome::wallpaper_label(ui, label, &text::LABEL_MD, hint);
        }
        ui.p.pop_opacity();
    }
}
