//! Matched card transitions and direct-manipulation paging. No second
//! full-resolution image is retained during a handoff. The adjacent frame
//! and the opening/closing image come from the bounded card cache.
use super::{
    Photos,
    zoom::{Pose, Projection},
};
use crate::{
    anim::Ease,
    apps::AppCx,
    geom::{Rect, Vec2},
    tokens::{Theme, motion},
    ui::Ui,
};

#[derive(Default)]
pub(super) struct Page {
    origin: Option<(Rect, f64)>,
    glide: Option<(Vec2, f64)>,
    last: Option<(usize, Rect)>,
    outgoing: Option<(usize, Rect, f64)>,
    pub(super) strip: Option<(usize, usize)>,
}

impl Page {
    pub(super) fn open(&mut self, rect: Rect, ui: &Ui) {
        self.origin = ui.look.animations.then_some((rect, ui.now));
    }

    pub(super) fn leave(&mut self, now: f64) {
        self.outgoing = self.last.take().map(|(i, r)| (i, r, now));
        self.origin = None;
        self.glide = None;
        self.strip = None;
    }

    pub(super) fn settle(&mut self, ui: &mut Ui, offset: Vec2) {
        self.glide = (ui.look.animations && offset.length() > 1.).then_some((offset, ui.now));
        self.origin = None;
        ui.anims.mark_active();
    }

    pub(super) fn cancel(&mut self) {
        self.glide = None;
        self.origin = None;
    }

    fn progress(ui: &mut Ui, start: f64) -> f32 {
        if !ui.look.animations {
            return 1.;
        }
        let t = ((ui.now - start) as f32 / motion::BASE).clamp(0., 1.);
        if t < 1. {
            ui.anims.mark_active();
        }
        Ease::Out.apply(t)
    }

    pub(super) fn displacement(delta: Vec2, area: Rect, touch: bool, swipe: bool) -> Vec2 {
        if delta.length() <= 8. {
            return Vec2::ZERO;
        }
        if touch && delta.y.abs() > delta.x.abs() * 1.2 {
            let y = if delta.y < 0. {
                (delta.y * 0.25).max(-60.)
            } else {
                delta.y.min(area.h * 0.72)
            };
            Vec2::new(0., y)
        } else if swipe {
            Vec2::new(delta.x.clamp(-area.w, area.w), 0.)
        } else {
            Vec2::ZERO
        }
    }

    pub(super) fn back(&mut self, ui: &mut Ui, i: usize, target: Rect) -> Option<(Rect, f32)> {
        let (index, r, start) = self.outgoing?;
        let k = Self::progress(ui, start);
        if k >= 1. {
            self.outgoing = None;
            return None;
        }
        (i == index).then(|| (r.lerp(&target, k), k))
    }
}

impl Photos {
    /// Reuse the library's decoded card for a matched transition. The
    /// player supplies the real destination, accounting for a side queue,
    /// aspect fit and the user's artwork setting. Only geometry survives.
    pub(in crate::apps) fn player_arrival(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        target: Option<Rect>,
        name: &str,
        folder: &str,
    ) {
        let index = self.album.index;
        let Some(item) = self.album.entries.get(index) else {
            return;
        };
        let same = item.path.rsplit_once('/').is_some_and(|(dir, leaf)| {
            leaf == name && (dir == folder || dir.is_empty() && folder == "/")
        });
        let Some(target) = target.filter(|r| {
            same && !r.is_empty() && ui.look.animations && (!item.audio() || ui.views.video.artwork)
        }) else {
            self.page.last = None;
            if !same || !ui.look.animations {
                self.page.origin = None;
            }
            return;
        };
        self.page.last = Some((index, target));
        let Some((tile, at)) = self.page.origin else {
            return;
        };
        let k = Page::progress(ui, at);
        if k >= 1. || tile.is_empty() || tile.intersect(&body).is_empty() {
            self.page.origin = None;
            return;
        }
        // The player is already decoding and feeding its mixer at this
        // point. The thumbnail overlays only the short handoff interval.
        ui.p.push_clip(body, 0.);
        let fade = (k * k * k * k).clamp(0., 1.);
        ui.p.push_opacity(1. - fade);
        let surface = ui.views.photos.surface.color(ui.theme);
        ui.p.rect(
            body,
            0.,
            crate::gfx::Paint::Solid(surface.fade(1. - k * 0.78)),
        );
        self.media_transition_card(
            ui,
            index,
            tile.lerp(&target, k),
            ui.views.photos.media_radius * (1. - k),
        );
        ui.p.pop_opacity();
        ui.p.pop_clip();
    }

    pub(super) fn media_transition_card(&self, ui: &mut Ui, index: usize, to: Rect, radius: f32) {
        if !to.is_empty()
            && let Some(Some(image)) = self.cards.get(&index)
        {
            ui.p.bitmap_card(to, radius, ui.theme.surface_sunken, || Some(image.clone()));
        }
    }

    pub(in crate::apps) fn player_return(&mut self, now: f64) {
        self.page.leave(now);
    }

    pub(super) fn displacement(&mut self, cx: &mut AppCx, p: Projection) -> Vec2 {
        if let Some((start, pose)) = self.gesture.start
            && cx.ui.active == Some(cx.id("photo-canvas"))
            && !self.gesture.double
            && pose.zoom <= 1.001
        {
            let delta = cx.ui.mouse.sub(start);
            return Page::displacement(delta, p.area, cx.ui.touch, self.album.visible.len() > 1);
        }
        if let Some((offset, start)) = self.page.glide {
            let k = Page::progress(cx.ui, start);
            if k >= 1. {
                self.page.glide = None;
            }
            return offset.scale(1. - k);
        }
        Vec2::ZERO
    }

    fn fitted_card(&mut self, cx: &mut AppCx, index: usize, area: Rect, t: Theme) {
        let size = self
            .cards
            .get(&index)
            .and_then(|v| v.as_ref())
            .map_or((16, 10), |(_, image)| image.dimensions());
        let frame = Projection::new(area, size, cx.ui.p.scale).rect(Pose::default());
        self.card(cx.ui, index, frame, 0., t);
    }

    pub(super) fn draw_page(&mut self, cx: &mut AppCx, p: Projection, t: Theme) {
        let d = cx.ui.views.photos;
        let pose = self.zoom.sample(cx.ui.now);
        let offset = self.displacement(cx, p);
        let index = self.album.index;
        let strip = self
            .page
            .strip
            .and_then(|(_, k)| self.album.visible.get(k).copied());
        cx.ui.push_clip(p.area, 0.);
        if let Some(i) = strip.filter(|&i| i != index) {
            self.fitted_card(cx, i, p.area, t);
            cx.ui.pop_clip();
            return;
        }
        if offset.x.abs() > 0.5 && self.album.visible.len() > 1 {
            let side = if offset.x < 0. { 1 } else { -1 };
            if let Some(i) = self.album.step(side) {
                let x = offset.x + side as f32 * (p.area.w + d.slide_gap);
                self.fitted_card(cx, i, p.area.translate(Vec2::new(x, 0.)), t);
            }
        }
        let origin = self.page.origin;
        let mut r = p.rect(pose);
        let mut radius = 0.;
        let mut alpha = if self.image.is_some() { 1. } else { 0. };
        if let Some((tile, at)) = origin {
            let k = Page::progress(cx.ui, at);
            if k >= 1. {
                self.page.origin = None;
            }
            r = tile.lerp(&r, k);
            radius = d.media_radius * (1. - k);
            if k < 1. {
                alpha = 0.;
            }
        }
        if self.image.is_some() && cx.ui.look.animations {
            let progress = ((cx.ui.now - self.appear) as f32 / motion::BASE).clamp(0., 1.);
            if progress < 1. || pose != self.zoom.target {
                cx.ui.anims.mark_active();
            }
            let arrival = Ease::Out.apply(progress);
            if self.page.glide.is_none() && offset.x == 0. {
                r.x += self.direction * (1. - arrival) * d.travel;
            }
            alpha *= arrival;
        }
        let fall = (offset.y.max(0.) / p.area.h.max(1.)).min(1.);
        r = r
            .scale_about(r.center(), 1. - fall * 0.54)
            .translate(offset);
        self.page.last = Some((index, r));
        cx.ui.p.push_opacity(1. - fall * 0.48);
        if alpha < 0.999 && self.cards.get(&index).is_some_and(Option::is_some) {
            self.card(cx.ui, index, r, radius, t);
        }
        if let Some(pic) = &self.image
            && alpha > 0.
        {
            cx.ui.p.push_opacity(alpha);
            cx.ui
                .p
                .media_frame(cx.id("photo-stream"), r, pic.identity(), &pic.image);
            cx.ui.p.pop_opacity();
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
    }
}
