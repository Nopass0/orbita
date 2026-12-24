//! A lifted group keeps stable source identities rather than offsets into
//! a filtered grid. The album or star catalogue is written once, on drop.
use super::{Photos, album::Album};
use crate::{
    Color, Rect, TouchPhase, Vec2,
    anim::Ease,
    apps::AppCx,
    gfx::{Paint, Shadow},
    icons::Icon,
    input::MouseButtons,
    tokens::text,
    ui::{CursorKind, Ui, id2},
};
use alloc::{format, string::String, vec::Vec};

const LIMIT: usize = 32;
const FACE_COUNT: usize = 4;

#[derive(Default)]
pub(super) struct Stack {
    cards: Vec<Card>,
    drag: Option<Drag>,
    taps: Vec<(u64, usize, Vec2)>,
}

struct Card {
    index: usize,
    path: String,
    start: Vec2,
    lifted: f64,
}

struct Drag {
    primary: Option<u64>,
    index: usize,
    start: Vec2,
    time: f64,
    traveled: bool,
}

impl Stack {
    pub fn active(&self) -> bool {
        !self.cards.is_empty()
    }
    pub fn holding(&self) -> bool {
        self.drag.is_some()
    }

    pub fn paths(&self, album: &Album) -> Option<Vec<String>> {
        if !self.active()
            || self.cards.iter().any(|card| {
                !album.grid.contains(&card.index)
                    || !album
                        .entries
                        .get(card.index)
                        .is_some_and(|entry| entry.path == card.path)
            })
        {
            return None;
        }
        Some(self.cards.iter().map(|c| c.path.clone()).collect())
    }

    fn push(&mut self, album: &Album, index: usize, start: Vec2, now: f64) {
        if self.cards.len() >= LIMIT || self.contains(index) {
            return;
        }
        if let Some(entry) = album.entries.get(index) {
            self.cards.push(Card {
                index,
                path: entry.path.clone(),
                start,
                lifted: now,
            });
        }
    }

    fn contains(&self, index: usize) -> bool {
        self.cards.iter().any(|card| card.index == index)
    }

    pub fn toggle(&mut self, album: &Album, index: usize, now: f64) {
        if self.contains(index) {
            self.cards.retain(|card| card.index != index);
        } else {
            self.push(album, index, Vec2::ZERO, now);
        }
    }

    pub fn begin(&mut self, cx: &mut AppCx, album: &Album, index: usize, start: Vec2) {
        let scope = cx.id("media-stack-drag");
        let ui = &mut cx.ui;
        let primary = ui
            .input
            .active_touches()
            .min_by(|a, b| {
                a.position
                    .sub(ui.mouse)
                    .length()
                    .total_cmp(&b.position.sub(ui.mouse).length())
            })
            .map(|contact| contact.id);
        if ui.touch && primary.is_none() {
            return;
        }
        if !self.contains(index) && self.cards.len() == LIMIT {
            return;
        }
        self.push(album, index, start, ui.now);
        for card in &mut self.cards {
            card.lifted = ui.now;
            if card.start == Vec2::ZERO {
                card.start = start;
            }
        }
        self.drag = Some(Drag {
            primary,
            index,
            start,
            time: ui.now,
            traveled: false,
        });
        self.taps.clear();
        ui.capture_gesture(scope);
        ui.anims.mark_active();
    }

    /// Forget movement on cancellation. Never infer a successful release
    /// from an incomplete snapshot or one belonging to another window.
    pub fn validate(&mut self, cx: &mut AppCx) {
        let Some(drag) = &mut self.drag else { return };
        let scope = cx.id("media-stack-drag");
        let ui = &mut cx.ui;
        if !cx.focused
            || ui.popup.is_some()
            || ui.active != Some(scope)
            || !ui.input.buttons.has(MouseButtons::LEFT) && !ui.left_released()
            || drag.primary.is_some_and(|owner| {
                !ui.input.touches.iter().any(|c| {
                    c.id == owner
                        && if ui.left_released() {
                            c.phase == TouchPhase::End
                        } else {
                            c.active()
                        }
                })
            })
            || ui
                .input
                .touches
                .iter()
                .any(|t| t.phase == TouchPhase::Cancel)
        {
            *self = Self::default();
            if ui.active == Some(scope) {
                ui.active = None;
            }
            return;
        }
        drag.traveled |= drag.start.sub(ui.mouse).length() > 12.;
        self.taps.retain(|&(id, _, at)| {
            ui.input
                .touches
                .iter()
                .any(|t| t.id == id && t.position.sub(at).length() <= 13.)
        });
        ui.cursor = CursorKind::Move;
    }

    /// Only a single desktop tile can leave this library. The shell
    /// revalidates the source, receiver, file and permission at release.
    pub fn external(&mut self, cx: &mut AppCx, album: &Album, body: Rect) {
        if cx.ui.touch || !cx.focused || body.inset(-3.).contains(cx.ui.mouse) {
            return;
        }
        let [card] = self.cards.as_slice() else {
            return;
        };
        let Some(drag) = &self.drag else { return };
        if drag.index == card.index
            && drag.primary.is_none()
            && album.grid.contains(&card.index)
            && album
                .entries
                .get(card.index)
                .is_some_and(|entry| entry.path == card.path)
            && cx
                .ui
                .arm_media_share(drag.start, cx.wid, &card.path, Icon::IImage)
        {
            *self = Self::default();
        }
    }

    pub fn tile(&mut self, ui: &mut Ui, album: &Album, index: usize, area: Rect) {
        let Some(primary) = self.drag.as_ref().and_then(|d| d.primary) else {
            return;
        };
        // Secondary fingers pick by their own clipped hit location. If a
        // contact slides across multiple thumbnails it never becomes a tap.
        for n in 0..ui.input.touches.len() {
            let t = ui.input.touches[n];
            if t.id == primary || !area.contains(t.position) || !ui.point_uncovered(t.position) {
                continue;
            }
            match t.phase {
                TouchPhase::Start if self.taps.len() < crate::MAX_TOUCHES => {
                    self.taps.push((t.id, index, t.position));
                }
                TouchPhase::End if self.taps.iter().any(|&(id, i, _)| id == t.id && i == index) => {
                    self.taps.retain(|&(id, _, _)| id != t.id);
                    self.push(album, index, area.center(), ui.now);
                    ui.anims.mark_active();
                }
                _ => {}
            }
        }
    }

    pub fn mark(&self, ui: &mut Ui, index: usize, r: Rect) {
        if !self.contains(index) {
            return;
        }
        let circle = Rect::new(r.right() - 28., r.y + 5., 23., 23.);
        let tint = ui.theme.accent;
        ui.p.rect(r, 7., Paint::Solid(tint.fade(0.14)));
        ui.p.rect(circle, 11.5, Paint::Solid(tint));
        ui.p.stroke_rect(circle, 11.5, 1.65, Color::WHITE);
        ui.icon_w(Icon::ICheck, circle.inset(4.), Color::WHITE, 1.28);
    }
}

#[derive(Clone, Copy)]
enum Drop {
    Favorites,
    Album,
    Share,
    Cancel,
}

impl Photos {
    pub(super) fn stack_bar(&mut self, cx: &mut AppCx, area: Rect, body: Rect) {
        let scope = cx.id("media-stack-target");
        let lang = cx.settings.language;
        let t = cx.ui.theme;
        let drag = self.browse.stack.holding();
        let area = if area.h < 46. {
            body.split_bottom(70.).1
        } else {
            area
        };
        let tray = area.center_box(
            (area.w - 16.).clamp(130., 412.),
            (area.h - 8.).clamp(42., 58.),
        );
        cx.ui.p.fresh_lenses();
        cx.ui.lens(tray, tray.h * 0.5, t.surface_raised.fade(0.87));
        let (items, cancel) = tray.inset(4.).split_right(43.);
        // Present the one-copy action only while the system chooser
        // has a recipient. Multi-item drops remain local to the library.
        let can_share = matches!(&self.browse.stack.cards[..], [card]
            if self.may_offer(cx, card.index, &card.path));
        let (items, share) = items.split_right(if can_share {
            (items.w * 0.33).clamp(42., 108.)
        } else {
            0.
        });
        let (star, albums) = items.split_left(items.w * 0.5);
        let mut drop = None;
        for (i, (op, icon, title, cell)) in [
            (
                Drop::Favorites,
                Icon::IHeart,
                lang.text("Избранное", "Favorites"),
                star,
            ),
            (
                Drop::Album,
                Icon::IBook,
                lang.text("В альбом", "Add to album"),
                albums,
            ),
            (Drop::Cancel, Icon::IClose, "", cancel),
            (
                Drop::Share,
                Icon::IShare,
                lang.text("Передать", "Share"),
                share,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if matches!(op, Drop::Share) && !can_share {
                continue;
            }
            let key = id2(scope, i as u64);
            let hit = cx.ui.interact(key, cell);
            let ready = drag && cell.contains(cx.ui.mouse) && cx.ui.hovering(cell);
            if hit.clicked || ready && cx.ui.left_released() {
                drop = Some(op);
            }
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            let glow = cx.ui.hover_t(id2(key, 20), ready || hit.hovered);
            let ink = t.ink.mix(t.accent_text, glow);
            cx.ui
                .p
                .rect(cell, cell.h * 0.5, Paint::Solid(t.accent.fade(0.24 * glow)));
            let w = cx.ui.p.measure(&text::LABEL_13, title);
            if cell.w > w + 41. && !title.is_empty() {
                let (glyph, caption) = cell.center_box(w + 29., cell.h).split_left(25.);
                cx.ui.icon(icon, glyph.center_box(20., 20.), ink);
                cx.ui.p.text_in(caption, &text::LABEL_13, title, ink, 0.5);
            } else {
                cx.ui.icon(icon, cell.center_box(21., 21.), ink);
            }
        }
        if drag && cx.ui.left_released() {
            let held = self.browse.stack.drag.take().unwrap();
            self.browse.stack.taps.clear();
            if drop.is_none() {
                if !held.traveled && self.browse.stack.cards.len() == 1 {
                    self.browse.stack = Default::default();
                    self.item_menu(cx, held.index, held.start);
                } else if !body.contains(cx.ui.mouse) {
                    self.browse.stack = Default::default();
                }
            }
            cx.ui.anims.mark_active();
        }
        match drop {
            Some(Drop::Favorites) => self.add_selection(cx, true),
            Some(Drop::Album) => self.add_selection(cx, false),
            Some(Drop::Share) => {
                if let [card] = &self.browse.stack.cards[..]
                    && self.offer(cx, card.index, &card.path)
                {
                    self.browse.stack = Default::default();
                }
            }
            Some(Drop::Cancel) => self.browse.stack = Default::default(),
            None => {}
        }
        self.stack_faces(cx, body);
    }

    fn stack_faces(&mut self, cx: &mut AppCx, body: Rect) {
        let Some(drag) = &self.browse.stack.drag else {
            return;
        };
        let animated = cx.ui.look.animations;
        let now = cx.ui.now;
        let len = self.browse.stack.cards.len();
        let side = cx
            .ui
            .views
            .photos
            .stack_size
            .min(body.w * 0.32)
            .min(body.h * 0.44);
        let stamp = if animated {
            (((now - drag.time) as f32) / 0.22).clamp(0., 1.)
        } else {
            1.
        };
        let ease = Ease::Settle.apply(stamp);
        let lift = if cx.ui.touch {
            side * 0.92
        } else {
            side * 0.47
        };
        let target = Vec2::new(
            cx.ui
                .mouse
                .x
                .clamp(body.x + side * 0.58, body.right() - side * 0.62),
            (cx.ui.mouse.y - lift * ease).clamp(body.y + side * 0.48, body.bottom() - side * 0.44),
        );
        let count = FACE_COUNT.min(len);
        let t = cx.ui.theme;
        for n in 0..count {
            let back = (count - n - 1) as f32;
            let card = &self.browse.stack.cards[len - count + n];
            let index = card.index;
            let progress = if animated {
                (((now - card.lifted) as f32) / 0.24).clamp(0., 1.)
            } else {
                1.
            };
            if progress < 1. {
                cx.ui.anims.mark_active();
            }
            let k = Ease::Settle.apply(progress);
            let center = card
                .start
                .add(target.sub(card.start).scale(k))
                .add(Vec2::new(-back * 5. * ease, -back * 5. * ease));
            let width = side * (0.67 + k * 0.33 - back * 0.032);
            let r = Rect::new(
                center.x - width * 0.5,
                center.y - width * 0.39,
                width,
                width * 0.78,
            );
            let radius = width * 0.126;
            if n == 0 {
                cx.ui.p.shadow(
                    r,
                    radius,
                    Shadow::new(0., 9., 18., 0., Color::BLACK.fade(0.34)),
                );
            }
            self.card(cx.ui, index, r, radius, t);
            cx.ui.p.stroke_rect(r, radius, 1., Color::WHITE.fade(0.64));
        }
        let badge = Rect::new(
            target.x + side * 0.5 - 18.,
            target.y - side * 0.39 - 7.,
            27.,
            27.,
        );
        cx.ui.p.rect(badge, 14., Paint::Solid(t.accent));
        cx.ui.p.stroke_rect(badge, 14., 1.4, Color::WHITE);
        let number = format!("{len}");
        cx.ui
            .p
            .text_in(badge, &text::LABEL_MD, &number, Color::WHITE, 0.5);
    }
}
