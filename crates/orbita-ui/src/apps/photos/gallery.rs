//! A single rolling cache serves both the library and the filmstrip.
use super::Photos;
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::{Theme, motion, text},
    ui::{CursorKind, Ui, id2},
};
use alloc::format;
use orbita_abi::shell_actions as sdk;

impl Photos {
    fn card(&mut self, ui: &mut Ui, index: usize, r: Rect, radius: f32, t: Theme) {
        match self.cards.get(&index) {
            Some(Some(card)) => {
                ui.p.bitmap_card(r, radius, t.surface_sunken, || Some(card.clone()))
            }
            Some(None) => {
                ui.p.rect(r, radius, Paint::Solid(t.surface_sunken));
                let s = r.h.min(28.) * 0.72;
                ui.icon(Icon::IImage, r.center_box(s, s), t.ink_faint);
            }
            None => {
                self.request_card(index);
                ui.p.rect(r, radius, Paint::Solid(t.ink.fade(0.07)));
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.operation == super::Operation::Card(index))
                {
                    ui.activity(r.center_box(15., 15.), t.ink_muted);
                }
            }
        }
    }

    fn filters(&mut self, cx: &mut AppCx, row: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let d = cx.ui.views.photos;
        let scope = cx.id("photo-library");
        let h = if cx.ui.touch { 42. } else { 34. };
        let mut required = 0.;
        let mut widths = [0.; sdk::PHOTOS_LIBRARY.len()];
        for i in d.library.iter() {
            let op = sdk::PHOTOS_LIBRARY[i];
            let w = if matches!(op, "all" | "starred") {
                let (label, _, _) = self.label(lang, op, false);
                cx.ui.p.measure(&text::LABEL_13, label) + 44.
            } else {
                h
            };
            widths[i] = w;
            required += w + 4.;
        }
        let n = d.library.iter().len().max(1) as f32;
        let narrow = required > row.w;
        let width = (row.w / n - 4.).min(h);
        let mut x = row.x;
        for i in d.library.iter() {
            let op = sdk::PHOTOS_LIBRARY[i];
            let w = if narrow { width } else { widths[i] };
            let r = Rect::new(x, row.center().y - h * 0.5, w, h);
            x += w + 4.;
            if narrow || !matches!(op, "all" | "starred") {
                self.button(cx, scope, r, op, t);
                continue;
            }
            let uid = id2(scope, i as u64);
            let a = cx.ui.interact(uid, r);
            let hover = cx.ui.hover_t(uid, a.hovered);
            let on = (op == "starred") == self.album.filtered;
            let active = cx.ui.anim(
                id2(uid, 12),
                if on { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let c = t.ink_muted.mix(t.accent_text, active);
            let fill = t.ink.fade(hover * 0.055).mix(t.accent_soft, active);
            cx.ui.p.rect(r, r.h * 0.5, Paint::Solid(fill));
            let (label, icon, _) = self.label(lang, op, false);
            let (glyph, caption) = r.inset_xy(10., 0.).split_left(18.);
            cx.ui.icon(icon, glyph.center_box(16., 16.), c);
            cx.ui.p.text_in(caption, &text::LABEL_13, label, c, 0.75);
            if a.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            if a.clicked {
                self.action(cx, op, r);
            }
        }
    }

    pub(super) fn grid(&mut self, cx: &mut AppCx, body: Rect) {
        let touch = cx.ui.touch;
        let d = cx.ui.views.photos;
        let lang = cx.settings.language;
        let t = cx.ui.theme;
        let margin = if touch { d.inset } else { 22. };
        let compact = body.w < 600.;
        let height = if compact { 108. } else { 82. };
        let (header, viewport) = body.split_top(height);
        let header = header.inset_xy(margin, 0.);
        let (title, filters) = if compact {
            header.split_top(52.)
        } else {
            header.split_right(312.)
        };
        let label = self
            .album
            .folder
            .as_deref()
            .and_then(|name| name.rsplit('/').next())
            .filter(|s| !s.is_empty())
            .unwrap_or(lang.text("Медиатека", "Library"));
        let count = format!("{}", self.album.visible.len());
        let size = if title.w >= 178. {
            text::TITLE_LG
        } else {
            text::TITLE_MD
        };
        let label = cx.ui.p.ellipsize(&size, label, (title.w - 60.).max(1.));
        let tw = cx.ui.p.measure(&size, &label);
        let (title, badge) = title.split_left(tw + 12.);
        cx.ui.p.text_in(title, &size, &label, t.ink, 0.);
        cx.ui
            .p
            .text_in(badge, &text::LABEL_MD, &count, t.ink_muted, 0.);
        self.filters(cx, filters);
        if self.album.visible.is_empty() {
            let r = viewport.center_box(viewport.w, 90.);
            let (icon, caption) = r.split_top(56.);
            let (glyph, label) = if self.album.filtered {
                (
                    Icon::IHeart,
                    lang.text("Пока нет избранного", "No favorites yet"),
                )
            } else {
                (
                    Icon::IImage,
                    lang.text("В папке нет снимков", "No pictures here"),
                )
            };
            cx.ui.icon(glyph, icon.center_box(36., 36.), t.ink_faint);
            cx.ui
                .p
                .text_in(caption, &text::TITLE_SM, label, t.ink_muted, 0.5);
            return;
        }
        let gap = if touch {
            (d.spacing / 3.).max(2.)
        } else {
            d.spacing
        };
        let width = viewport.w - margin * 2.;
        let min = if touch { d.thumb * 0.57 } else { d.thumb };
        let mut cols = (((width + gap) / (min + gap)) as usize).clamp(1, 24);
        // Every visible tile must fit the cache, even on wide 4K displays.
        let (w, h, step) = loop {
            let w = (width + gap) / cols as f32 - gap;
            let h = if touch { w } else { w * 0.63 };
            let step = h + gap + if touch { 0. } else { 32. };
            let rows = (viewport.h / step) as usize + 2;
            if cols == 1 || rows * cols <= super::MAX_CARDS {
                break (w, h, step);
            }
            cols -= 1;
        };
        if self.reveal {
            if let Some(i) = self.album.position() {
                let y = (i / cols) as f32 * step;
                if y < self.offset || y + step > self.offset + viewport.h {
                    self.offset = y - (viewport.h - step) * 0.5;
                }
            }
            self.reveal = false;
        }
        let len = self.album.visible.len();
        let rows = len.div_ceil(cols);
        let height = rows as f32 * step + 16.;
        let scroll_id = cx.id("photo-grid-scroll");
        let offset = cx.ui.scroll(scroll_id, viewport, height, &mut self.offset);
        let scope = cx.id("photo-grid");
        let first = (offset / step) as usize * cols;
        let last = (((offset + viewport.h) / step) as usize + 1) * cols;
        let mut select = None;
        cx.ui.push_clip(viewport, 0.);
        for pos in first..last.min(len) {
            let i = self.album.visible[pos];
            let uid = id2(scope, i as u64);
            let x = viewport.x + margin + (pos % cols) as f32 * (w + gap);
            let y = viewport.y + 4. + (pos / cols) as f32 * step - offset;
            let r = Rect::new(x, y, w, h);
            let a = cx.ui.interact(uid, Rect::new(x, y, w, step - gap));
            let hover = cx.ui.hover_t(uid, a.hovered);
            let radius = if touch {
                d.corner.min(gap * 2.)
            } else {
                d.corner + 3.
            };
            self.card(cx.ui, i, r, radius, t);
            if self.album.starred(i) {
                let heart = Rect::new(x + 6., r.bottom() - 26., 20., 20.);
                cx.ui
                    .icon(Icon::IHeartSolid, heart.inset(-1.), Color::BLACK.fade(0.4));
                cx.ui.icon(Icon::IHeartSolid, heart, Color::WHITE);
            }
            if hover > 0. {
                cx.ui
                    .p
                    .stroke_rect(r.inset(-1.), radius + 1., 2., t.accent_line.fade(hover));
                cx.ui
                    .p
                    .rect(r, radius, Paint::Solid(t.ink.fade(hover * 0.06)));
            }
            let name = self.album.entries[i].name();
            if !touch {
                let caption = Rect::new(x + 2., r.bottom() + 4., w - 4., 24.);
                let label = cx.ui.p.ellipsize(&text::LABEL_13, name, w - 4.);
                cx.ui.p.text_in(caption, &text::LABEL_13, &label, t.ink, 0.);
                if a.hovered && name != label {
                    cx.ui.show_tooltip(name, r);
                }
            }
            if a.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            if a.clicked {
                select = Some(i);
            }
        }
        cx.ui.pop_clip();
        if let Some(i) = select {
            self.select(i, 0.);
            cx.ui.anims.mark_active();
        }
    }

    pub(super) fn filmstrip(&mut self, cx: &mut AppCx, area: Rect, t: Theme) -> bool {
        let d = cx.ui.views.photos;
        let touch = cx.ui.touch;
        let len = self.album.visible.len();
        let Some(pos) = self.album.position() else {
            return false;
        };
        let pad = if touch { 3. } else { 7. };
        let gap = if touch { d.gap.min(3.) } else { d.gap };
        let h = area.h - pad * 2.;
        let w = if touch { h * 0.82 } else { h * 1.38 };
        let lift = if touch { h * 0.45 } else { 6. };
        let step = w + gap;
        let count = (((area.w - lift - 2. * pad + gap) / step) as usize)
            .min(len)
            .min(super::MAX_CARDS);
        if count == 0 {
            return false;
        }
        let first = pos.saturating_sub(count / 2).min(len - count);
        let group = area.center_box(count as f32 * step - gap + lift + pad * 2., area.h);
        let scope = cx.id("photo-strip");
        if !touch {
            cx.ui.p.rect(
                group,
                d.round,
                Paint::Solid(d.floating.color(t).fade(d.opacity)),
            );
            cx.ui.p.stroke_rect(group, d.round, 1., t.stroke_subtle);
        }
        let mut x = group.x + pad;
        let mut choice = None;
        for k in first..first + count {
            let i = self.album.visible[k];
            let selected = self.album.index == i;
            let width = if selected { w + lift } else { w };
            let r = Rect::new(x, group.y + pad, width, h);
            x += width + gap;
            let uid = id2(scope, i as u64);
            let a = cx.ui.interact(uid, r.inset_xy(-gap * 0.5, -pad));
            let hover = cx.ui.hover_t(uid, a.hovered);
            let rad = if touch { d.corner.min(4.) } else { d.corner };
            let dim = if selected {
                0.
            } else if touch {
                2.
            } else {
                1. - hover
            };
            let tile = r.inset_xy(0., dim);
            self.card(cx.ui, i, tile, rad, t);
            if selected {
                let c = if touch { t.ink } else { t.accent_line };
                cx.ui.p.stroke_rect(tile.inset(-1.5), rad + 1.5, 2., c);
            } else {
                cx.ui.p.rect(
                    tile,
                    rad,
                    Paint::Solid(Color::BLACK.fade(0.19 * (1. - hover))),
                );
            }
            if a.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if !touch {
                    cx.ui.show_tooltip(self.album.entries[i].name(), tile);
                }
            }
            if !selected && a.clicked {
                choice = Some(k);
            }
        }
        if let Some(k) = choice {
            self.slide = None;
            self.select(self.album.visible[k], if k > pos { 1. } else { -1. });
            cx.ui.anims.mark_active();
        } else if cx.ui.hovering(group) && cx.ui.input.wheel.y != 0. {
            self.slide = None;
            self.step(if cx.ui.input.wheel.y > 0. { 1 } else { -1 });
            cx.ui.anims.mark_active();
        }
        group.contains(cx.ui.mouse)
    }
}
