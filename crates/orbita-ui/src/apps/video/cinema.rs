//! Ambient light lives solely in the two unused bars around a local movie.
//! Each new decoded picture contributes at most 72 samples. No framebuffer
//! readback, second picture allocation or full-window blur is needed.
use super::{avi::Picture, design::Design};
use crate::{
    Color, Rect, Vec2,
    anim::Ease,
    gfx::Paint,
    tokens::motion,
    ui::{Ui, id2},
};
use alloc::boxed::Box;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    color: Color,
    center: f32,
}

impl Edge {
    fn sample(photo: &Picture, vertical: bool, far: bool) -> Self {
        let (w, h) = photo.image.dimensions();
        let view = Rect::new(0., 0., w as f32, h as f32);
        let [mut r, mut g, mut b, mut center, mut weight] = [0.; 5];
        for px in 0..12 {
            let t = (px as f32 + 0.5) / 12.;
            for (distance, slope) in [(0.035, 1.), (0.105, 0.75), (0.19, 0.5)] {
                let z = if far { 1. - distance } else { distance };
                let (u, v) = if vertical { (t, z) } else { (z, t) };
                let c = photo
                    .image
                    .cover_color(view, Vec2::new(view.w * u, view.h * v));
                let chroma = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
                let light = c.luma();
                let k = slope * (0.04 + chroma * chroma * 2. + light * light);
                r += c.r * k;
                g += c.g * k;
                b += c.b * k;
                center += t * k;
                weight += k;
            }
        }
        Self {
            color: Color::rgba(r / weight, g / weight, b / weight, 1.).saturate(1.28),
            center: (center / weight).clamp(0.17, 0.83),
        }
    }

    fn approach(&mut self, to: Self, k: f32) -> bool {
        self.color = self.color.mix(to.color, k);
        self.center += (to.center - self.center) * k;
        let near = (self.center - to.center).abs() < 0.001
            && (self.color.r - to.color.r).abs() < 0.002
            && (self.color.g - to.color.g).abs() < 0.002
            && (self.color.b - to.color.b).abs() < 0.002;
        if near {
            *self = to;
        }
        !near
    }

    fn shade(self, vertical: bool, far: bool, power: f32, large: bool) -> Paint {
        let c0 = Color::BLACK.mix(self.color, power);
        let c1 = Color::BLACK.mix(c0, 0.31);
        let c2 = Color::BLACK;
        let mid = 0.53;
        if large {
            // Linear gradients avoid a square root per pixel on large mattes.
            let angle = match (vertical, far) {
                (true, false) => 0.,
                (true, true) => 180.,
                (false, false) => 270.,
                (false, true) => 90.,
            };
            Paint::Linear {
                angle,
                c0,
                c1,
                c2,
                mid,
            }
        } else {
            let along = if far { 0. } else { 1. };
            let (cx, cy) = if vertical {
                (self.center, along)
            } else {
                (along, self.center)
            };
            Paint::Radial {
                cx,
                cy,
                rx: 0.98,
                ry: 0.98,
                c0,
                c1,
                c2,
                mid,
                end: 1.,
            }
        }
    }
}

struct Palette {
    identity: usize,
    vertical: bool,
    from: [Edge; 2],
    to: [Edge; 2],
    last: f64,
}

impl Palette {
    fn new(photo: &Picture, vertical: bool, now: f64) -> Self {
        let edges = [
            Edge::sample(photo, vertical, false),
            Edge::sample(photo, vertical, true),
        ];
        Self {
            identity: photo.identity,
            vertical,
            from: edges,
            to: edges,
            last: now,
        }
    }

    fn update(&mut self, photo: &Picture, vertical: bool, now: f64) -> bool {
        if self.vertical != vertical {
            *self = Self::new(photo, vertical, now);
            return false;
        }
        if self.identity != photo.identity {
            self.identity = photo.identity;
            self.to = [
                Edge::sample(photo, vertical, false),
                Edge::sample(photo, vertical, true),
            ];
        }
        let elapsed = (now - self.last).clamp(0., 1.) as f32;
        self.last = now;
        if self.from == self.to {
            return false;
        }
        // Elapsed time keeps the transition stable at different display rates.
        let amount = 1. - libm::expf(-elapsed * 7.8);
        self.from[0].approach(self.to[0], amount) | self.from[1].approach(self.to[1], amount)
    }
}

#[derive(Default)]
pub(super) struct Halo {
    selected: Option<bool>,
    palette: Option<Box<Palette>>,
}

impl Halo {
    pub(super) fn available(d: Design, animations: bool) -> bool {
        animations && d.ambient_power > 0.
    }

    pub(super) fn enabled(&self, d: Design, animations: bool) -> bool {
        Self::available(d, animations) && self.selected.unwrap_or(d.ambient)
    }

    pub(super) fn toggle(&mut self, d: Design, animations: bool) {
        if Self::available(d, animations) {
            self.selected = Some(!self.enabled(d, animations));
        }
    }

    pub(super) fn paint(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        body: Rect,
        frame: Rect,
        photo: &Picture,
    ) -> Option<Color> {
        let d = ui.views.video;
        if !Self::available(d, ui.look.animations) {
            self.palette = None;
            return None;
        }
        let target = if self.enabled(d, ui.look.animations) {
            1.
        } else {
            0.
        };
        let amount = ui.anim(id2(scope, 0x0735), target, motion::BASE, Ease::Out);
        if amount <= 0.001 {
            self.palette = None;
            return None;
        }
        let vertical = body.h - frame.h >= body.w - frame.w;
        let palette = self
            .palette
            .get_or_insert_with(|| Box::new(Palette::new(photo, vertical, ui.now)));
        if palette.update(photo, vertical, ui.now) {
            ui.anims.mark_active();
        }
        let gap = if vertical {
            frame.y - body.y
        } else {
            frame.x - body.x
        };
        let depth = d.ambient_depth.min(gap);
        let power = d.ambient_power * amount;
        if depth > 5. {
            let rects = if vertical {
                [
                    Rect::new(body.x, frame.y - depth, body.w, depth),
                    Rect::new(body.x, frame.bottom(), body.w, depth),
                ]
            } else {
                [
                    Rect::new(frame.x - depth, body.y, depth, body.h),
                    Rect::new(frame.right(), body.y, depth, body.h),
                ]
            };
            for (i, r) in rects.into_iter().enumerate() {
                let large = r.w * r.h * ui.p.scale * ui.p.scale > 24_000.;
                let effect = palette.from[i].shade(vertical, i != 0, power, large);
                ui.p.rect(r, 0., effect);
            }
        }
        // Also use this color for the standard translucent caption plate.
        let tint = palette.from[0].color.mix(palette.from[1].color, 0.68);
        Some(Color::BLACK.mix(tint, power))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        apps::video::{Movie, avi::DEMO},
        input::FrameInput,
    };
    use alloc::borrow::Cow;

    #[test]
    fn reduced_motion_or_zero_power_skips_sampling_and_forces_black() {
        let mut ui = Ui::new();
        ui.begin(&FrameInput {
            width: 480,
            height: 1040,
            ..Default::default()
        });
        let mut halo = Halo::default();
        let p = Movie::parse(Cow::Borrowed(DEMO))
            .unwrap()
            .picture(7)
            .unwrap();
        let body = Rect::new(0., 0., 480., 1040.);
        let frame = body.center_box(480., 270.);
        ui.look.animations = false;
        assert!(halo.paint(&mut ui, 1, body, frame, &p).is_none());
        assert!(halo.palette.is_none());
        ui.look.animations = true;
        let mut d = ui.views.video;
        assert!(halo.enabled(d, true));
        halo.toggle(d, true);
        assert!(!halo.enabled(d, true));
        halo.toggle(d, true);
        d.ambient_power = 0.;
        assert!(!halo.enabled(d, true));
        assert!(halo.paint(&mut ui, 1, body, frame, &p).is_some());
        assert!(halo.palette.is_some());
        ui.look.animations = false;
        assert!(halo.paint(&mut ui, 1, body, frame, &p).is_none());
        assert!(halo.palette.is_none());
    }

    #[test]
    fn palette_is_cached_smoothly_interpolated_and_settles_when_paused() {
        let m = Movie::parse(Cow::Borrowed(DEMO)).unwrap();
        let a = m.picture(0).unwrap();
        let b = m.picture(17).unwrap();
        let mut p = Palette::new(&a, true, 0.);
        let first = p.from;
        assert!(!p.update(&a, true, 1.));
        assert_eq!(p.from, first);
        assert!(p.update(&b, true, 1.032));
        assert_ne!(p.from, first);
        assert_ne!(p.from, p.to);
        assert!(!p.update(&b, true, 2.032));
        assert_eq!(p.from, p.to);
        assert!(!p.update(&b, false, 2.032));
        assert!(!p.vertical);
        assert!(!p.update(&b, false, 3.));
        assert!(
            p.from
                .iter()
                .all(|e| e.color.a == 1. && e.center.is_finite())
        );
    }
}
