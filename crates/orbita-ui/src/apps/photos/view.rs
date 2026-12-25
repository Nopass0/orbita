//! The canvas owns pointer capture for a pan or swipe. Overlaid controls
//! receive the first hit, excluding that pointer for its entire gesture.
use super::{
    Operation, Photos,
    zoom::{Pose, Projection},
};
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    tokens::{DARK, Theme, motion, text},
    ui::{CursorKind, Ui},
};

impl Photos {
    fn magnify(&mut self, ui: &mut Ui, p: Projection, value: f32, point: Vec2) {
        let target = if value == 1. {
            Pose::default()
        } else {
            p.focused(self.zoom.target, value, point)
        };
        self.zoom.move_to(target, ui.now, ui.look.animations);
        ui.anims.mark_active();
    }

    fn pointer(&mut self, cx: &mut AppCx, p: Projection, over: bool) {
        let uid = cx.id("photo-canvas");
        if over && cx.ui.active != Some(uid) {
            return;
        }
        let hit = cx.ui.interact(uid, p.area);
        let mouse = cx.ui.mouse;
        if hit.right_clicked {
            self.action(cx, "menu", Rect::new(mouse.x, mouse.y, 0., 0.));
            return;
        }
        if hit.hovered && self.zoom.target.zoom > 1.001 {
            cx.ui.cursor = CursorKind::Move;
        }
        let wheel = cx.ui.input.wheel.y;
        if hit.hovered && wheel != 0. && self.image.is_some() {
            let strength = libm::powf(1.2, (-wheel / 40.).clamp(-5., 5.));
            self.magnify(cx.ui, p, self.zoom.target.zoom * strength, mouse);
            self.slide = None;
        }
        if hit.pressed {
            self.page.cancel();
            self.gesture.double = hit.double_clicked;
            self.gesture.hide_at = None;
            self.slide = None;
            let start = self.zoom.sample(cx.ui.now);
            self.gesture.start = Some((mouse, start));
            if hit.double_clicked && self.image.is_some() {
                let zoom = if self.zoom.target.zoom > 1.001 {
                    1.
                } else {
                    p.limit
                };
                self.magnify(cx.ui, p, zoom, mouse);
            }
        }
        if cx.ui.active != Some(uid) {
            self.gesture.start = None;
            return;
        }
        let Some((start, initial)) = self.gesture.start else {
            return;
        };
        let delta = mouse.sub(start);
        let drag = delta.length() > 8.;
        let swipe = initial.zoom <= 1.001 && self.album.visible.len() > 1;
        if !self.gesture.double && drag && hit.down {
            if !swipe && initial.zoom > 1.001 {
                let pose = Pose {
                    pan: initial.pan.add(delta),
                    ..initial
                };
                self.zoom.rest(p.constrain(pose));
            }
        }
        if cx.ui.left_released() {
            if !self.gesture.double {
                if drag {
                    if initial.zoom <= 1.001 {
                        let offset =
                            super::paging::Page::displacement(delta, p.area, cx.ui.touch, swipe);
                        self.page.settle(cx.ui, offset);
                    }
                    if swipe
                        && delta.x.abs() > delta.y.abs() * 1.2
                        && delta.x.abs() > p.area.w.min(420.) * 0.14
                    {
                        let side = if delta.x < 0. { 1 } else { -1 };
                        let keep_hidden = self.gesture.hidden;
                        self.step(side);
                        self.gesture.hidden = keep_hidden;
                        self.direction = 0.;
                        let offset = delta.x.clamp(-p.area.w, p.area.w)
                            + side as f32 * (p.area.w + cx.ui.views.photos.slide_gap);
                        self.page.settle(cx.ui, Vec2::new(offset, 0.));
                    } else if cx.ui.touch
                        && delta.y.abs() > delta.x.abs() * 1.4
                        && initial.zoom <= 1.001
                    {
                        if delta.y < -58. && self.image.is_some() {
                            self.info = true;
                            self.gesture.hidden = false;
                        } else if delta.y > 72. {
                            if self.info {
                                self.info = false;
                            } else {
                                self.page.leave(cx.ui.now);
                                self.library();
                            }
                        }
                    }
                } else if hit.clicked && (cx.ui.touch || cx.ui.fullscreen == Some(cx.wid)) {
                    if self.info {
                        self.info = false;
                    } else {
                        self.gesture.hide_at = Some(cx.ui.now + 0.50);
                    }
                }
            }
            self.gesture.start = None;
            cx.ui.anims.mark_active();
        }
    }

    fn draw_picture(&mut self, cx: &mut AppCx, p: Projection, t: Theme) {
        let lang = cx.settings.language;
        self.fit = p.fit;
        self.zoom.restrict(p);
        if let Some((zoom, at)) = self.gesture.focus.take() {
            let point = if at == Vec2::ZERO {
                p.area.center()
            } else {
                at
            };
            self.magnify(cx.ui, p, zoom, point);
        }
        if !self.failed {
            self.draw_page(cx, p, t);
        } else {
            let msg = p.area.center_box(p.area.w.min(340.), 100.);
            let (icon, caption) = msg.split_top(48.);
            cx.ui
                .icon(Icon::IImage, icon.center_box(36., 36.), t.ink_faint);
            let (label, hint) = caption.split_top(30.);
            cx.ui.p.text_in(
                label,
                &text::TITLE_SM,
                lang.text("Не удалось открыть", "Unable to open"),
                t.ink,
                0.5,
            );
            let detail = lang.text("До 8 МиБ и 8,85 Мп", "Up to 8 MiB and 8.85 MP");
            cx.ui
                .p
                .text_in(hint, &text::BODY_SM, detail, t.ink_muted, 0.5);
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !matches!(p.operation, Operation::Card(_)))
            || self.needs_image()
        {
            let progress = self.pending.as_ref().and_then(|p| p.progress());
            let width = if progress.is_some() && p.area.w >= 150. {
                cx.ui.views.photos.opening_width.min(p.area.w - 28.)
            } else {
                52.
            };
            let rect = p.area.center_box(width, 52.);
            cx.ui.p.fresh_lenses();
            cx.ui
                .lens(rect, 26., t.surface_raised.fade(cx.ui.views.photos.glass));
            let (spinner, label) = rect.split_left(52.);
            cx.ui.activity(spinner.center_box(26., 26.), t.accent_text);
            if let Some(ratio) = progress.filter(|_| label.w > 0.) {
                let list = label.inset_xy(10., 8.).translate(Vec2::new(-5., 0.));
                let (header, track) = list.split_bottom(4.);
                let value = alloc::format!("{:.0}%", ratio * 100.);
                cx.ui.p.text_in(header, &text::LABEL_MD, &value, t.ink, 0.5);
                cx.ui.p.rect(track, 2., Paint::Solid(t.ink.fade(0.14)));
                if ratio > 0. {
                    cx.ui.p.rect(
                        track.split_left(track.w * ratio).0,
                        2.,
                        Paint::Solid(t.accent),
                    );
                }
            }
        }
    }

    fn advance(&mut self, cx: &mut AppCx) {
        let now = cx.ui.now;
        if self.gesture.hide_at.is_some_and(|t| now >= t) {
            self.gesture.hidden = !self.gesture.hidden;
            self.gesture.hide_at = None;
            cx.ui.anims.mark_active();
        }
        if self.slide.is_some_and(|at| now >= at) && !self.needs_image() {
            if cx.focused && cx.ui.popup.is_none() && cx.ui.active.is_none() {
                self.step(1);
            }
            self.slide = Some(now + cx.ui.views.photos.slide);
        }
        self.service(cx);
        self.playback_tick(cx.ui);
    }

    /// Draw either the library or the selected file.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let header = core::mem::take(&mut self.header);
        if core::mem::take(&mut self.reload_after_capture) {
            self.action(cx, "refresh", body);
        }
        if self.camera.is_none() {
            self.keyboard(cx, body);
        }
        if let Some(camera) = self.camera.as_mut() {
            use crate::apps::camera::Exit;
            cx.ui.push_clip(body, 0.);
            let exit = camera.ui(cx, body);
            cx.ui.pop_clip();
            if let Some(next) = exit {
                self.camera = None;
                match next {
                    Exit::Photo(path) => *self = Self::new(Some(&path), cx.sys),
                    Exit::Movie(path) => {
                        self.action(cx, "refresh", body);
                        cx.requests.push(crate::apps::Request::Open(
                            crate::apps::AppKind::Video,
                            Some(path),
                        ));
                    }
                    Exit::Album => self.action(cx, "refresh", body),
                }
                cx.ui.anims.mark_active();
            }
            return;
        }
        self.advance(cx);
        if body.w < 168. || body.h < 108. {
            return;
        }
        cx.ui.push_clip(body, 0.);
        if self.gallery {
            self.grid(cx, body);
        } else {
            self.viewer(cx, body, header);
        }
        cx.ui.pop_clip();
        if self.pending.is_some() || self.needs_image() {
            cx.ui.anims.mark_active();
        }
    }

    fn viewer(&mut self, cx: &mut AppCx, body: Rect, header: bool) {
        let d = cx.ui.views.photos;
        let phone = cx.ui.touch && body.h >= 220. && body.w >= 228.;
        let full = cx.ui.fullscreen == Some(cx.wid);
        let cinema = phone && d.cinema;
        let t = if cinema { DARK } else { cx.ui.theme };
        let fg = if cinema || full {
            Color::BLACK
        } else {
            d.canvas.color(t)
        };
        cx.ui.p.rect(body, 0., Paint::Solid(fg));
        let bottom = phone || body.w < d.info + 310.;
        let info = self.info && self.image.is_some();
        let slide = cx.ui.anim(
            cx.id("photo-inspector"),
            if info { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let hidden = self.gesture.hidden && (phone || full) && !info;
        let alpha = cx.ui.anim(
            cx.id("photo-chrome"),
            if hidden { 0. } else { 1. },
            motion::BASE,
            Ease::Out,
        );
        let (content, footer) = body.split_bottom(if phone { 0. } else { d.footer * alpha });
        let mut canvas;
        let pane = if bottom {
            let height = (content.h * 0.64).min(418.);
            let (main, pane) = content.split_bottom(height * slide);
            canvas = main;
            Rect::new(pane.x, pane.y, pane.w, height)
        } else {
            let (main, pane) = content.split_right(d.info * slide);
            canvas = main;
            Rect::new(pane.x, pane.y, d.info, pane.h)
        };
        let phone_area = content.inset_xy(d.inset, 8.);
        let travel = (1. - alpha) * d.travel;
        let top = phone_area
            .split_top(d.tap)
            .0
            .translate(Vec2::new(0., -travel));
        let bar = phone_area
            .split_bottom(d.tap)
            .1
            .translate(Vec2::new(0., travel));
        let pad = if phone { 6. } else { 12. };
        let strip = if phone {
            Rect::new(
                canvas.x + 5.,
                bar.y - d.compact - 10.,
                canvas.w - 10.,
                d.compact,
            )
        } else {
            Rect::new(
                canvas.x + pad,
                canvas.bottom() - d.strip - pad,
                canvas.w - pad * 2.,
                d.strip,
            )
        };
        let film = self.strip.unwrap_or(d.film)
            && self.album.visible.len() > 1
            && strip.y > canvas.y + 70.
            && (!bottom || slide <= 0.01);
        if !film || alpha <= 0.01 || cx.ui.active != Some(cx.id("photo-strip")) {
            self.page.strip = None;
        }
        if film && !d.overlay {
            canvas.h -= (strip.h + pad * 2.) * alpha;
        }
        let margin = if phone {
            0.
        } else {
            d.margin.min(canvas.h * 0.18).min(canvas.w * 0.18)
        };
        let size = self
            .image
            .as_ref()
            .map(|pic| pic.image.dimensions())
            .or_else(|| {
                self.cards
                    .get(&self.album.index)?
                    .as_ref()
                    .map(|(_, pic)| pic.dimensions())
            })
            .unwrap_or((1, 1));
        let p = Projection::new(canvas.inset(margin), size, cx.ui.p.scale);
        let pinching = self.pinch(cx, p, |point| {
            slide > 0.001 && pane.contains(point) || alpha > 0.01 && (
                phone && (top.contains(point) || bar.contains(point))
                || film && strip.contains(point))
        });
        self.draw_picture(cx, p, t);
        cx.ui.p.fresh_lenses();
        let mouse = cx.ui.mouse;
        let mut over = false;
        if alpha > 0.01 {
            cx.ui.p.push_opacity(alpha);
            if phone && slide < 0.99 {
                cx.ui.p.push_opacity(1. - slide);
                self.phone_top(cx, top, t);
                self.phone_bottom(cx, bar, t);
                cx.ui.p.pop_opacity();
                over |= top.contains(mouse) || bar.contains(mouse);
            } else if !phone {
                self.status(cx, footer, header);
                over |= footer.contains(mouse);
            }
            if film {
                over |= self.filmstrip(cx, strip, t);
            }
            cx.ui.p.pop_opacity();
        }
        if slide > 0.001 {
            cx.ui.push_clip(content, 0.);
            self.inspector(cx, pane, t, bottom);
            cx.ui.pop_clip();
            over |= pane.contains(mouse);
        }
        if !self.gallery && !pinching {
            self.pointer(cx, p, over);
        }
    }
}
