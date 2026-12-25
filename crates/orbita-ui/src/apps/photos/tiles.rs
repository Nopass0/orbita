//! Virtualized media grid. Only visible cards are requested. Album changes
//! and repeated seeks can retire an old thumbnail ticket without blocking.
use super::{Photos, album::Scope};
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    tokens::{motion, text},
    ui::{CursorKind, id2},
};
use alloc::format;

impl Photos {
    pub(super) fn grid(&mut self, cx: &mut AppCx, body: Rect) {
        self.browse.stack.validate(cx);
        let d = cx.ui.views.photos;
        let compact = cx.ui.touch || body.w < d.sidebar + 486. || body.h < 242.;
        let top_tabs = cx.ui.touch && d.landscape_header && body.w >= 760. && body.w > body.h;
        let (content, tabs) =
            if self.browse.stack.active() && (top_tabs || !compact && !d.floating_tabs) {
                body.split_bottom(70.)
            } else if top_tabs {
                (body, Rect::default())
            } else if compact || d.floating_tabs {
                let tabs = (d.tap + 29.).min((body.h - 102.).max(0.));
                body.split_bottom(if tabs >= 46. { tabs } else { 0. })
            } else {
                let (rail, content) = body.split_left(d.sidebar);
                self.library_rail(cx, rail);
                (content, Rect::default())
            };
        let height = (d.tap + if compact { 32. } else { 34. })
            .min(content.h * 0.43)
            .max(43.);
        let (header, viewport) = content.split_top(height);
        self.library_header(cx, header, compact, top_tabs);
        if self.browse.albums {
            self.albums_view(cx, viewport);
        } else if self.album.grid.is_empty() {
            self.library_empty(cx, viewport);
        } else {
            self.media_tiles(cx, viewport, compact);
        }
        self.browse.stack.external(cx, &self.album, body);
        if self.browse.stack.active() {
            self.stack_bar(cx, tabs, body);
        } else if !tabs.is_empty() {
            cx.ui.p.fresh_lenses();
            self.library_tabs(cx, tabs);
        }
    }

    fn library_empty(&self, cx: &mut AppCx, area: Rect) {
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let (glyph, label) = if !self.album.query.is_empty() {
            (Icon::ISearch, l.text("Ничего не найдено", "No results"))
        } else {
            match &self.album.scope {
                Scope::Stars => (
                    Icon::IHeart,
                    l.text("Пока нет избранного", "No favorites yet"),
                ),
                Scope::Audio => (
                    Icon::IVolume,
                    l.text("Пока нет аудиозаписей", "No recordings yet"),
                ),
                Scope::Videos => (Icon::IFilmstrip, l.text("Пока нет видео", "No videos yet")),
                Scope::Photos => (Icon::IImage, l.text("Пока нет снимков", "No photos yet")),
                Scope::Album(_) => (Icon::IBook, l.text("Альбом пуст", "Empty album")),
                Scope::All => (
                    Icon::IGrid,
                    l.text("В папке нет фото и видео", "No photos or videos here"),
                ),
            }
        };
        let r = area.center_box(area.w, 108.);
        let (icon, rest) = r.split_top(58.);
        let (title, hint) = rest.split_top(26.);
        let label = cx.ui.p.ellipsize(&text::TITLE_SM, label, area.w - 16.);
        cx.ui.icon(glyph, icon.center_box(40., 40.), t.ink_faint);
        cx.ui.p.text_in(title, &text::TITLE_SM, &label, t.ink, 0.5);
        if matches!(&self.album.scope, Scope::Album(_)) && self.album.query.is_empty() {
            let msg = if cx.ui.touch {
                l.text("Удерживайте фото в разделе «Все»", "Hold a photo in All")
            } else {
                l.text(
                    "Нажмите правой кнопкой на снимке в разделе «Все»",
                    "Right-click a photo in All",
                )
            };
            let msg = cx.ui.p.ellipsize(&text::BODY_SM, msg, area.w - 12.);
            cx.ui
                .p
                .text_in(hint, &text::BODY_SM, &msg, t.ink_muted, 0.5);
        }
    }

    fn media_tiles(&mut self, cx: &mut AppCx, area: Rect, compact: bool) {
        let touch = cx.ui.touch;
        let d = cx.ui.views.photos;
        let t = cx.ui.theme;
        let recording_rows =
            self.album.scope == Scope::Audio && !self.browse.audio_grid && area.w >= 288.;
        let caption = !recording_rows && !touch && d.captions;
        let gap = if recording_rows {
            (d.spacing * 0.50).clamp(3., 10.)
        } else if touch {
            (d.spacing * 0.32).clamp(2., 8.)
        } else {
            d.spacing
        };
        let pad = if touch {
            (gap * 1.5).min(d.inset)
        } else if compact {
            d.inset
        } else {
            d.spacing + 8.
        };
        let width = (area.w - pad * 2.).max(1.);
        let min = d.thumb * if self.browse.compact { 0.68 } else { 1. };
        let mut cols = if recording_rows {
            // One finger-friendly column in portrait. In landscape keep
            // the wide list compact without changing keyboard traversal.
            ((width + gap) / (d.thumb * 2.15).clamp(325., 500.)) as usize
        } else if touch {
            let landscape = area.w >= 600. && area.w > area.h;
            let count = if landscape {
                d.landscape_columns
            } else {
                d.columns
            };
            count + usize::from(self.browse.compact) * if landscape { 2 } else { 1 }
        } else {
            ((width + gap) / (min + gap)) as usize
        };
        cols = cols
            .clamp(1, 24)
            .min(((width + gap) / (56. + gap)) as usize)
            .max(1);
        let (w, h, step) = loop {
            let w = (width + gap) / cols as f32 - gap;
            let h = if recording_rows {
                d.row_height
            } else if touch {
                w
            } else {
                w * 0.65
            };
            let step = h + gap + if caption { 31. } else { 0. };
            if cols <= 1 || ((area.h / step) as usize + 2) * cols <= super::MAX_CARDS {
                break (w, h, step);
            }
            cols -= 1;
        };
        self.browse.columns = cols;
        if self.reveal {
            if let Some(pos) = self.album.grid.iter().position(|&i| i == self.album.index) {
                let y = (pos / cols) as f32 * step;
                if y < self.offset || y + step > self.offset + area.h {
                    self.offset = y - (area.h - step) * 0.5;
                }
            }
            self.reveal = false;
        }
        let len = self.album.grid.len();
        let total = len.div_ceil(cols) as f32 * step + 10.;
        let off = if self.browse.stack.holding() {
            // One owner. Driving a stack never triggers list inertia.
            let pointer = cx.ui.mouse;
            let edge = 34_f32.min(area.h * 0.18);
            let distance = if area.contains(pointer) {
                (pointer.y - area.bottom() + edge).max(0.) + (pointer.y - area.y - edge).min(0.)
            } else {
                0.
            };
            let old = self.offset;
            self.offset = (old + distance * cx.ui.dt * 10.).clamp(0., (total - area.h).max(0.));
            if self.offset != old {
                cx.ui.anims.mark_active();
            }
            self.offset
        } else {
            cx.ui
                .scroll(cx.id("photo-grid-scroll"), area, total, &mut self.offset)
        };
        if cx.ui.panning() || cx.ui.input.wheel.y != 0. {
            self.browse.hold = None;
        }
        let scope = cx.id("photo-grid");
        let first = (off / step) as usize * cols;
        let last = (((off + area.h) / step) as usize + 1) * cols;
        let mut open = None;
        let mut returning = None;
        let mut menu = None;
        cx.ui.push_clip(area, 0.);
        if recording_rows {
            // All small transport lenses sample one stable backdrop.
            cx.ui.p.fresh_lenses();
        }
        for p in first..last.min(len) {
            let i = self.album.grid[p];
            let key = id2(scope, i as u64);
            let x = area.x + pad + (p % cols) as f32 * (w + gap);
            let y = area.y + 4. + (p / cols) as f32 * step - off;
            let r = Rect::new(x, y, w, h);
            // A press on the title must not start playback when released
            // over the trailing control, or vice versa.
            let hit = if recording_rows && super::recordings::on_play(d, r, cx.ui.mouse) {
                id2(key, 5)
            } else {
                key
            };
            let a = cx.ui.interact(hit, Rect::new(x, y, w, step - gap));
            let target = if recording_rows {
                super::recordings::artwork(d, r)
            } else {
                r
            };
            if let Some((from, k)) = self.page.back(cx.ui, i, target) {
                returning = Some((i, from, k));
            }
            self.browse.stack.tile(cx.ui, &self.album, i, target);
            if a.pressed {
                self.browse.hold = Some((i, cx.ui.mouse, cx.ui.now));
            }
            if let Some((index, at, start)) = self.browse.hold
                && index == i
            {
                let moved = at.sub(cx.ui.mouse).length() > 9.;
                if cx.ui.panning() || touch && moved {
                    self.browse.hold = None;
                } else if a.down && (touch && cx.ui.now - start >= d.hold_time || !touch && moved) {
                    self.browse.hold = None;
                    if !touch || cx.ui.input.active_touches().next().is_some() {
                        self.browse.stack.begin(cx, &self.album, i, at);
                    } else if d.item.iter().len() > 0 {
                        // Plain one-pointer devices keep the original context menu.
                        cx.ui.active = None;
                        menu = Some((i, at));
                    }
                } else if a.down && touch {
                    cx.ui.anims.mark_active();
                } else if cx.ui.left_released() {
                    self.browse.hold = None;
                    if a.clicked {
                        if cx.ui.input.mods.ctrl || self.browse.stack.active() {
                            self.browse.stack.toggle(&self.album, i, cx.ui.now);
                            self.album.index = i;
                            self.browse.focus = true;
                            cx.ui.anims.mark_active();
                        } else {
                            open = Some((i, r));
                        }
                    }
                }
            }
            if a.right_clicked && !self.browse.stack.holding() {
                menu = Some((i, cx.ui.mouse));
            }
            if a.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            let hover = cx.ui.hover_t(key, !touch && a.hovered);
            let press = cx.ui.hover_t(id2(key, 3), a.down);
            let fade = cx.ui.anim(
                id2(key, 4),
                if self.cards.contains_key(&i) { 1. } else { 0. },
                motion::BASE,
                Ease::Soft,
            );
            let enter = if let Some(start) = self.browse.jump.filter(|_| cx.ui.look.animations) {
                let delay = ((p - first).min(12) as f32) * 0.009;
                let k = (((cx.ui.now - start) as f32 - delay) / motion::BASE).clamp(0., 1.);
                if k < 1. {
                    cx.ui.anims.mark_active();
                }
                Ease::Out.apply(k)
            } else {
                1.
            };
            let focus = self.browse.focus && i == self.album.index;
            if recording_rows {
                let lift = d.travel * (1. - enter) * 0.38 - d.lift * hover * 0.35;
                cx.ui
                    .p
                    .push_transform(r.center(), 1. - press * 0.018, Vec2::new(0., lift));
                cx.ui.p.push_opacity(0.38 + enter * 0.62);
                self.recording_row(cx, i, r, hover.max(press), enter * fade, focus);
                self.browse.stack.mark(cx.ui, i, target);
                cx.ui.p.pop_opacity();
                cx.ui.p.pop_transform();
                continue;
            }
            let radius = if touch {
                d.media_radius.min(gap * 1.65)
            } else {
                d.media_radius
            };
            let lift = -d.lift * hover + d.travel * (1. - enter) * 0.45;
            cx.ui.p.push_transform(
                r.center(),
                1. + hover * 0.012 - press * 0.045,
                Vec2::new(0., lift),
            );
            cx.ui.p.push_opacity(0.36 + enter * 0.64);
            if fade < 0.999 {
                cx.ui.p.rect(r, radius, Paint::Solid(t.ink.fade(0.06)));
            }
            let ready = self.cards.contains_key(&i);
            if ready
                && fade < 0.999
                && let Some(stock) = self.album.entries[i].stock
            {
                cx.ui.p.wallpaper_preview(
                    r,
                    radius,
                    t.surface_sunken,
                    stock,
                    &mut self.stock_preview,
                );
            }
            if ready {
                cx.ui.p.push_opacity(fade);
            }
            self.card(cx.ui, i, r, radius, t);
            if ready {
                cx.ui.p.pop_opacity();
            }
            if hover > 0. || focus {
                let pad = if touch { 0. } else { -1. };
                cx.ui.p.stroke_rect(
                    r.inset(pad),
                    radius + 1.,
                    2.,
                    t.accent_line.fade(if focus { 1. } else { hover * 0.65 }),
                );
            }
            if self.album.starred(i) {
                let heart = Rect::new(x + 6., r.bottom() - 26., 20., 20.);
                cx.ui
                    .icon(Icon::IHeartSolid, heart.inset(-1.), Color::BLACK.fade(0.4));
                cx.ui.icon(Icon::IHeartSolid, heart, Color::WHITE);
            }
            if self.album.entries[i].movie() {
                let duration = self.durations.get(&i).map(|total| {
                    let n = if self.album.entries[i].audio() {
                        (*total as usize).max(1)
                    } else {
                        libm::ceil(*total) as usize
                    };
                    format!("{}:{:02}", n / 60, n % 60)
                });
                let label = duration.as_deref().filter(|_| w > 94.);
                let badge = Rect::new(x, r.bottom() - 29., w - 6., 23.);
                let bw = label.map_or(23., |s| cx.ui.p.measure(&text::LABEL_SM, s) + 32.);
                let pill = badge.split_right(bw).1;
                cx.ui
                    .p
                    .rect(pill, pill.h / 2., Paint::Solid(Color::BLACK.fade(0.56)));
                let (glyph, caption) = pill.split_left(23.);
                cx.ui
                    .icon(Icon::IPlay, glyph.center_box(14., 14.), Color::WHITE);
                if let Some(s) = label {
                    cx.ui
                        .p
                        .text_in(caption, &text::LABEL_SM, s, Color::WHITE, 0.);
                }
            }
            self.browse.stack.mark(cx.ui, i, target);
            let filename = self.album.entries[i].name();
            let name = self
                .labels
                .get(&i)
                .map(|(s, _)| s.as_str())
                .filter(|s| cx.ui.views.video.metadata && !s.is_empty())
                .unwrap_or(filename);
            if caption {
                let r = Rect::new(x + 2., r.bottom() + 5., w - 4., 23.);
                let label = cx.ui.p.ellipsize(&text::LABEL_13, name, w - 4.);
                cx.ui.p.text_in(r, &text::LABEL_13, &label, t.ink, 0.);
                if a.hovered && name != label {
                    cx.ui.show_tooltip(name, r);
                }
            }
            cx.ui.p.pop_opacity();
            cx.ui.p.pop_transform();
        }
        cx.ui.pop_clip();
        if let Some((i, r, k)) = returning {
            cx.ui.p.push_opacity(1. - k * k);
            if self.album.entries[i].movie() {
                self.media_transition_card(cx.ui, i, r, d.media_radius * k);
            } else {
                self.card(cx.ui, i, r, d.media_radius * k, t);
            }
            cx.ui.p.pop_opacity();
        }
        if let Some((i, at)) = menu {
            self.item_menu(cx, i, at);
        } else if let Some((i, r)) = open {
            if recording_rows && self.play_in_library(cx, i, r) {
                return;
            }
            self.open_item(cx, i);
            let tile = if recording_rows {
                super::recordings::artwork(d, r)
            } else {
                r
            };
            if !self.gallery
                || self.album.entries[i].movie() && self.cards.get(&i).is_some_and(Option::is_some)
            {
                self.page.open(tile, cx.ui);
            }
        }
    }
}
