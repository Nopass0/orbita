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

impl Photos {
    pub(super) fn card(&mut self, ui: &mut Ui, index: usize, r: Rect, radius: f32, t: Theme) {
        if self.cards.contains_key(&index) {
            self.touch_card(index);
        }
        if self.album.entries[index].audio() {
            self.request_card(index);
            let broken = self.cards.contains_key(&index) && !self.durations.contains_key(&index);
            let labels = self.labels.get(&index).filter(|_| ui.views.video.metadata);
            let cover = self
                .cards
                .get(&index)
                .and_then(Option::as_ref)
                .filter(|_| ui.views.video.artwork);
            recording_card(
                ui,
                self.album.entries[index].name(),
                r,
                radius,
                t,
                broken,
                labels,
                cover,
            );
            return;
        }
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
                if let Some(stock) = self.album.entries[index].stock {
                    ui.p.wallpaper_preview(
                        r,
                        radius,
                        t.surface_sunken,
                        stock,
                        &mut self.stock_preview,
                    );
                    return;
                }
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
        let scope = cx.id("photo-strip");
        if cx.ui.active != Some(scope) {
            self.page.strip = None;
        }
        let first = self
            .page
            .strip
            .map(|(first, _)| first.min(len - count))
            .unwrap_or_else(|| pos.saturating_sub(count / 2).min(len - count));
        let group = area.center_box(count as f32 * step - gap + lift + pad * 2., area.h);
        if !touch {
            cx.ui
                .lens(group, d.round, d.floating.color(t).fade(d.opacity));
        }
        let hit = cx
            .ui
            .interact(scope, group.inset_xy(0., if touch { -4. } else { 0. }));
        let captured = cx.ui.active == Some(scope);
        if captured || hit.hovered {
            cx.ui.cursor = CursorKind::Hand;
        }
        let target = self.page.strip.map_or(pos, |(_, k)| k);
        let destination = target.clamp(first, first + count - 1) as f32 - first as f32;
        let focus = cx
            .ui
            .anim(id2(scope, u64::MAX), destination, motion::FAST, Ease::Soft)
            .clamp(0., (count - 1) as f32);
        let mut x = group.x + pad;
        let mut choice = first;
        for k in first..first + count {
            let i = self.album.visible[k];
            let selected = k == target;
            let amount = (1. - (focus - (k - first) as f32).abs()).max(0.);
            let width = w + lift * amount;
            let r = Rect::new(x, group.y + pad, width, h);
            x += width + gap;
            if cx.ui.mouse.x >= r.x - gap * 0.5 {
                choice = k;
            }
            let uid = id2(scope, i as u64);
            let over = hit.hovered && r.inset_xy(-gap * 0.5, -pad).contains(cx.ui.mouse);
            let hover = cx.ui.hover_t(uid, over);
            let rad = if touch { d.corner.min(4.) } else { d.corner };
            let dim = (1. - amount) * if touch { 2. } else { 1. - hover };
            let tile = r.inset_xy(0., dim);
            self.card(cx.ui, i, tile, rad, t);
            if amount > 0.001 {
                let c = if touch { t.ink } else { t.accent_line };
                cx.ui
                    .p
                    .stroke_rect(tile.inset(-1.5), rad + 1.5, 2., c.fade(amount));
            }
            if !selected {
                cx.ui.p.rect(
                    tile,
                    rad,
                    Paint::Solid(Color::BLACK.fade(0.19 * (1. - hover))),
                );
            }
            if over && !touch && !captured {
                cx.ui.show_tooltip(self.album.entries[i].name(), tile);
            }
        }
        if captured {
            self.slide = None;
            let cancel = (group.center().y - cx.ui.mouse.y).abs() > group.h * 2.5;
            if hit.down && !cancel {
                if self.page.strip != Some((first, choice)) {
                    cx.ui.anims.mark_active();
                }
                self.page.strip = Some((first, choice));
                let label = self.album.entries[self.album.visible[choice]].name();
                let width = (cx.ui.p.measure(&text::LABEL_13, label) + 32.).min(group.w.max(64.));
                let title = Rect::new(group.center().x - width / 2., group.y - 42., width, 32.);
                cx.ui.lens(title, 16., d.floating.color(t).fade(d.opacity));
                cx.ui
                    .p
                    .text_in(title.inset_xy(12., 0.), &text::LABEL_13, label, t.ink, 0.5);
            } else {
                self.page.strip = None;
                if !cancel && cx.ui.left_released() && choice != pos {
                    self.select(
                        self.album.visible[choice],
                        if choice > pos { 1. } else { -1. },
                    );
                }
                cx.ui.anims.mark_active();
            }
        } else if hit.hovered && cx.ui.input.wheel.y != 0. {
            self.slide = None;
            self.step(if cx.ui.input.wheel.y > 0. { 1 } else { -1 });
            cx.ui.anims.mark_active();
        }
        group.contains(cx.ui.mouse)
    }
}

// A recording has no synthetic cover frame. A legible file label and
// container badge keep adjacent tracks distinguishable on a dense grid.
fn recording_card(
    ui: &mut Ui,
    name: &str,
    r: Rect,
    radius: f32,
    t: Theme,
    broken: bool,
    labels: Option<&(alloc::string::String, alloc::string::String)>,
    cover: Option<&crate::system::Thumbnail>,
) {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let title = labels
        .map(|(s, _)| s.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(stem);
    let artist = labels.map(|(_, s)| s.as_str()).filter(|s| !s.is_empty());
    // A consistent container tint makes a mixed-format album scannable.
    let family = match ext.to_ascii_lowercase().as_str() {
        "m4a" | "aac" => t.amb_rose,
        "webm" | "weba" => t.amb_cyan,
        "ogg" | "opus" => t.amb_indigo,
        "wav" | "flac" => t.amb_teal,
        _ => t.amb_amber,
    };
    let tint = if broken {
        t.danger
    } else {
        t.accent.mix(family.with_alpha(1.), 0.78)
    };
    let base = if cover.is_some() {
        Color::BLACK
    } else {
        t.surface_raised
    };
    let angle = 120. + (crate::ui::id(name) % 100) as f32;
    if let Some(image) = cover {
        ui.p.bitmap_card(r, radius, t.surface_sunken, || Some(image.clone()));
        ui.p.rect(
            r,
            radius,
            Paint::Linear {
                angle: 180.,
                c0: Color::BLACK.fade(0.12),
                c1: Color::BLACK.fade(if ui.touch || !ui.views.photos.captions {
                    0.54
                } else {
                    0.08
                }),
                c2: Color::BLACK.fade(0.58),
                mid: 0.52,
            },
        );
    } else {
        ui.p.rect(
            r,
            radius,
            Paint::Linear {
                angle,
                c0: base.mix(tint, 0.15),
                c1: base.mix(tint, 0.32),
                c2: base.mix(tint, 0.62),
                mid: 0.70,
            },
        );
    }
    if r.w < 46. || r.h < 48. {
        return;
    }
    let ink = if cover.is_some() { Color::WHITE } else { t.ink };
    let pad = (r.w * 0.08).clamp(5., 15.);
    let inset = r.inset(pad);
    let header = inset.split_top(25.).0;
    if header.w > 76. && (ui.touch || !ui.views.photos.captions || r.h < 100.) {
        let icon = header.split_left(23.).0;
        ui.icon_w(Icon::IVolume, icon.center_box(21., 21.), ink, 1.35);
    }
    let format = ext.to_ascii_uppercase();
    if header.w >= 43. {
        let width = (ui.p.measure(&text::LABEL_SM, &format) + 15.).min(header.w);
        let chip = header.split_right(width).1.center_box(width, 21.);
        ui.p.rect(chip, 10.5, Paint::Solid(base.fade(0.52)));
        ui.p.text_in(chip, &text::LABEL_SM, &format, ink, 0.5);
    }
    if !ui.touch && ui.views.photos.captions && r.h >= 100. {
        if cover.is_some() {
            return;
        }
        let side = (r.h * 0.28).min(46.);
        ui.icon_w(Icon::IVolume, r.center_box(side, side), ink.fade(0.80), 1.3);
    } else if r.h > 78. {
        let show_credit = artist.is_some() && inset.h >= 99.;
        let group = inset.center_box(inset.w, if show_credit { 44. } else { 23. });
        let label = group.split_top(23.).0;
        let font = if inset.w > 109. {
            &text::LABEL_MD
        } else {
            &text::LABEL_SM
        };
        let title = ui.p.ellipsize(font, title, label.w);
        ui.p.text_in(label, font, &title, ink, 0.);
        if let Some(artist) = artist.filter(|_| show_credit) {
            let caption = group.split_bottom(20.).1;
            let label = ui.p.ellipsize(&text::LABEL_SM, artist, caption.w);
            ui.p.text_in(caption, &text::LABEL_SM, &label, ink.fade(0.8), 0.);
        }
    }
}
