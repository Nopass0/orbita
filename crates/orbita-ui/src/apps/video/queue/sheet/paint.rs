use super::*;
use crate::{
    apps::photos::recordings::{badge, tint},
    color::Color,
    gfx::{Paint, Shadow},
    icons::Icon,
    tokens::text,
    ui::id,
};
use alloc::{format, string::String};

impl Sheet {
    fn control(&self, ui: &mut Ui, scope: u64, index: usize, rect: Rect, icon: Icon, active: bool) {
        if rect.is_empty() {
            return;
        }
        let t = ui.theme;
        let pressed = self
            .drag
            .as_ref()
            .is_some_and(|c| c.mode == Hit::Header(index));
        let amount = ui.anim(
            id2(scope, 0x50af + index as u64),
            if pressed { 1. } else { 0. },
            motion::FAST,
            Ease::Soft,
        );
        let side = 37. - 3. * amount;
        let shape = rect.center_box(side, side);
        let ink = if active { t.on_accent } else { t.ink };
        ui.p.rect(
            shape,
            side * 0.5,
            Paint::Solid(if active {
                t.accent
            } else {
                t.ink.fade(0.07 + 0.06 * amount)
            }),
        );
        ui.p.stroke_rect(shape, side * 0.5, 1., t.ink.fade(0.035));
        ui.icon_w(icon, shape.center_box(18., 18.), ink, 1.8);
    }

    fn heading(&self, ui: &mut Ui, scope: u64, g: &Layout, p: &Player, lang: Language) {
        let t = ui.theme;
        let width = g
            .buttons
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| r.x)
            .fold(g.panel.right(), f32::min)
            - g.panel.x;
        let top = if self.search.is_some() {
            g.panel.y + 7.
        } else {
            g.rows.y - 54.
        };
        let title = Rect::new(g.panel.x + 21., top, (width - 25.).max(0.), 44.);
        let label = if self.edit {
            lang.text("Изменить", "Edit queue")
        } else {
            lang.text("Очередь", "Up Next")
        };
        let font = if title.w > 123. {
            &text::TITLE_LG
        } else {
            &text::TITLE_MD
        };
        let fitted = ui.p.ellipsize(font, label, title.w);
        ui.p.text_in(title, font, &fitted, t.ink, 0.);
        if self.search.is_none() {
            let handle = Rect::new(g.panel.center().x - 20., g.panel.y + 10., 40., 4.);
            ui.p.rect(handle, 2., Paint::Solid(t.ink.fade(0.25)));
        }
        self.control(
            ui,
            scope,
            0,
            g.buttons[0],
            if p.playing { Icon::IPause } else { Icon::IPlay },
            false,
        );
        self.control(
            ui,
            scope,
            1,
            g.buttons[1],
            if self.edit {
                Icon::ICheck
            } else {
                Icon::IPencil
            },
            self.edit,
        );
        self.control(ui, scope, 2, g.buttons[2], Icon::IClose, false);
    }

    fn footer(&self, ui: &mut Ui, scope: u64, g: &Layout, q: &Queue, lang: Language) {
        let t = ui.theme;
        let area = g.footer;
        ui.p.rect(area.split_top(1.).0, 0., Paint::Solid(t.ink.fade(0.095)));
        let (label, end) = area.split_right(56.);
        let text = lang.text("Играть по порядку", "Continue to next track");
        let fitted = ui.p.ellipsize(&text::TITLE_SM, text, label.w - 4.);
        ui.p.text_in(label, &text::TITLE_SM, &fitted, t.ink, 0.);
        let fraction = ui.anim(
            id2(scope, 0x5312),
            if q.continue_playing { 1. } else { 0. },
            motion::BASE,
            Ease::Out,
        );
        let switch = end.center_box(50., 30.);
        ui.p.rect(
            switch,
            15.,
            Paint::Solid(t.ink.fade(0.17).mix(t.accent, fraction)),
        );
        let knob = Rect::new(switch.x + 3. + fraction * 20., switch.y + 3., 24., 24.);
        ui.p.shadow(
            knob,
            12.,
            Shadow::new(0., 1.5, 4., 0., Color::BLACK.fade(0.16)),
        );
        ui.p.rect(knob, 12., Paint::Solid(Color::WHITE));
    }

    fn row(
        &self,
        ui: &mut Ui,
        scope: u64,
        q: &Queue,
        p: &Player,
        g: &Layout,
        i: usize,
        dragging: bool,
    ) {
        let slot = i;
        let Some(i) = self.source(slot).filter(|i| *i < q.paths.len()) else {
            return;
        };
        let path = &q.paths[i];
        let row = q.rows.get(i);
        let tag = (i == q.index).then(|| p.pipeline.tags.as_ref()).flatten();
        let key = id2(id2(scope, 0x51a2), id(path));
        let t = ui.theme;
        let d = ui.views.video;
        let mut target = slot as f32;
        if dragging && let Some(finger) = &self.drag {
            target = ((ui.mouse.y - finger.grab - g.rows.y + self.scroll) / g.row).clamp(
                self.scroll / g.row,
                (g.rows.h + self.scroll - g.row) / g.row,
            );
        }
        let position = ui.anim(
            id2(key, 1),
            target,
            if dragging || self.filtered() {
                0.
            } else {
                motion::BASE
            },
            Ease::Out,
        );
        let base = g.rect(position, self.scroll).inset_xy(0., 2.);
        if base.bottom() <= g.rows.y || base.y >= g.rows.bottom() {
            return;
        }
        let current = q.cursor() == i;
        let selected = ui.anim(
            id2(key, 2),
            if current { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let pointer = self.drag.as_ref().is_some_and(|f| f.mode == Hit::Row(slot))
            || !ui.touch && self.drag.is_none() && ui.hovering(base) && g.rows.contains(ui.mouse);
        let pressed = ui.anim(
            id2(key, 3),
            if pointer { 1. } else { 0. },
            motion::FAST,
            Ease::Soft,
        );
        let is_swipe = self.drag.as_ref().is_some_and(|f| f.mode == Hit::Swipe(i));
        let open = if self.reveal == Some(i) {
            if is_swipe { self.slide } else { REVEAL }
        } else {
            0.
        };
        let slide = ui.anim(
            id2(key, 4),
            open,
            if is_swipe { 0. } else { motion::BASE },
            Ease::Out,
        );
        let r = base.translate(Vec2::new(-slide, 0.));
        let corner = (g.radius * 0.55).min(19.);
        if slide > 1. {
            let remove = base.split_right(slide - 1.).1;
            ui.p.rect(remove, corner.min(remove.w * 0.5), Paint::Solid(t.danger));
            if remove.w > 21. {
                ui.icon(Icon::IMinus, remove.center_box(21., 21.), Color::WHITE);
            }
        }
        if dragging {
            ui.p.shadow(
                r,
                corner,
                Shadow::new(0., 5., 20., -3., Color::BLACK.fade(0.30)),
            );
            ui.p.rect(r, corner, Paint::Solid(t.surface_raised));
        }
        if selected > 0.001 || pressed > 0.001 {
            ui.p.rect(
                r,
                corner,
                Paint::Solid(t.accent.fade(0.12 * selected + 0.085 * pressed)),
            );
        }
        if self.key_focus && self.focus == slot {
            ui.p.stroke_rect(r.inset(1.), corner, 2., t.accent);
        }
        let (name, ext) = {
            let name = path.rsplit('/').next().unwrap_or(path);
            name.rsplit_once('.').unwrap_or((name, ""))
        };
        let (mut left, handle) = r.split_right(HANDLE);
        let edit = ui.anim(
            id2(key, 5),
            if self.edit { 1. } else { 0. },
            motion::BASE,
            Ease::Out,
        );
        if edit > 0.001 {
            let (remove, content) = left.split_left(edit * HANDLE);
            if q.can_remove(i) {
                let badge = remove.center_box(22. * edit, 22. * edit);
                ui.p.rect(badge, 11. * edit, Paint::Solid(t.danger));
                ui.icon(
                    Icon::IMinus,
                    badge.center_box(16. * edit, 16. * edit),
                    Color::WHITE,
                );
            }
            left = content;
        }
        let size = (g.row - 16.).min(56.);
        let (tile, body) = left.split_left(size + 18.);
        let art = tile.center_box(size, size);
        let radius = (size * 0.22).min(13.);
        let picture = if d.artwork {
            tag.and_then(|tags| tags.cover.clone())
                .or_else(|| row.and_then(|r| r.picture()))
        } else {
            None
        };
        if let Some(image) = picture {
            ui.p.bitmap_card(art, radius, t.surface_sunken, || Some(image));
            ui.p.stroke_rect(art.inset(0.5), radius, 1., t.ink.fade(0.10));
        } else {
            badge(
                ui,
                art,
                radius,
                tint(t, ext),
                row.and_then(|r| r.signal),
                1.,
            );
        }
        if current {
            ui.p.rect(
                art,
                radius,
                Paint::Solid(Color::BLACK.fade(0.33 * selected)),
            );
            if q.loading() {
                ui.activity(art.center_box(21., 21.), Color::WHITE);
            } else {
                ui.icon(
                    if p.playing { Icon::IPause } else { Icon::IPlay },
                    art.center_box(18., 18.),
                    Color::WHITE,
                );
            }
        }
        let duration = row
            .and_then(|r| r.duration)
            .or_else(|| (i == q.index).then(|| p.movie.duration()));
        let (area, time) = body.split_right(if duration.is_some() && body.w > 154. {
            51.
        } else {
            0.
        });
        if !time.is_empty()
            && let Some(seconds) = duration
        {
            let n = libm::ceil(seconds) as usize;
            let length = format!("{}:{:02}", n / 60, n % 60);
            ui.p.text_in(time, &text::LABEL_SM, &length, t.ink_muted, 1.);
        }
        let title = tag
            .map(|a| a.title.as_str())
            .filter(|v| d.metadata && !v.is_empty())
            .or_else(|| {
                row.map(|r| r.title.as_str())
                    .filter(|v| d.metadata && !v.is_empty())
            })
            .unwrap_or(name);
        let artist = tag
            .map(|a| a.artist.as_str())
            .filter(|v| d.metadata && !v.is_empty())
            .or_else(|| {
                row.map(|r| r.artist.as_str())
                    .filter(|v| d.metadata && !v.is_empty())
            });
        let mut byline = artist.map(String::from).unwrap_or_default();
        if artist.is_some() {
            byline.push_str("  ·  ");
        }
        byline.push_str(&ext.to_ascii_uppercase());
        let label = area.center_box((area.w - 6.).max(0.), 42.);
        let (top, bottom) = label.split_top(23.);
        let title = ui.p.ellipsize(&text::TITLE_SM, title, label.w);
        let subtitle = ui.p.ellipsize(&text::LABEL_13, &byline, label.w);
        ui.p.text_in(
            top,
            &text::TITLE_SM,
            &title,
            t.ink.mix(t.accent_text, selected * 0.70),
            0.,
        );
        ui.p.text_in(bottom, &text::LABEL_13, &subtitle, t.ink_muted, 0.);
        if !self.filtered() {
            for y in [-5., 0., 5.] {
                let shape = handle.center_box(17., 2.).translate(Vec2::new(0., y));
                ui.p.rect(shape, 1., Paint::Solid(t.ink.fade(0.31 + 0.31 * edit)));
            }
        }
        if !current && !dragging && slot + 1 < self.length(q) {
            let line = body.split_bottom(1.).1.translate(Vec2::new(0., 2.));
            ui.p.rect(line, 0., Paint::Solid(t.ink.fade(0.075)));
        }
    }

    pub(super) fn paint(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        q: &Queue,
        p: &Player,
        body: Rect,
        g: &Layout,
        lang: Language,
        interactive: bool,
    ) {
        let t = ui.theme;
        let d = ui.views.video;
        self.backdrop(ui, body);
        ui.p.push_opacity((self.open * 2.).min(1.));
        let panel = g.panel;
        if d.glass {
            // Reuse the controls' one snapshot of the cover and backdrop.
            ui.lens(panel, g.radius, t.surface_raised.fade(d.opacity.max(0.76)));
        } else {
            ui.p.rect(panel, g.radius, Paint::Solid(t.surface_raised));
        }
        ui.p.push_clip(panel, g.radius);
        self.heading(ui, scope, g, p, lang);
        self.search_field(ui, scope, q, p, g, lang, interactive);
        ui.p.push_clip(g.rows, 0.);
        let dragged = self.drag.as_ref().and_then(|f| {
            if let Hit::Drag(i) = f.mode {
                Some(i)
            } else {
                None
            }
        });
        let first = (self.scroll / g.row) as usize;
        let end = (first + g.fraction() + 3).min(self.length(q));
        for i in first.saturating_sub(2)..end {
            if dragged != Some(i) {
                self.row(ui, scope, q, p, g, i, false);
            }
        }
        if let Some(i) = dragged.filter(|&i| i < q.paths.len()) {
            self.row(ui, scope, q, p, g, i, true);
        }
        if g.max > 0. && (self.drag.is_some() || self.velocity.abs() > 2.) {
            let length = (g.rows.h * g.rows.h / (g.max + g.rows.h)).max(24.);
            let y = g.rows.y + (g.rows.h - length) * self.scroll / g.max;
            ui.p.rect(
                Rect::new(g.rows.right() - 3., y, 3., length),
                1.5,
                Paint::Solid(t.ink.fade(0.32)),
            );
        }
        ui.p.pop_clip();
        self.footer(ui, scope, g, q, lang);
        ui.p.pop_clip();
        ui.p.pop_opacity();
    }
}
