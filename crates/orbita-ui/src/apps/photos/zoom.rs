//! Zoom is relative to fit. Target and current pose are independent so a
//! wheel burst never resets the focal point to the centre of the viewport.
use crate::{
    anim::Ease,
    geom::{Rect, Vec2},
    tokens::motion,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub zoom: f32,
    pub pan: Vec2,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            zoom: 1.,
            pan: Vec2::ZERO,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Projection {
    pub area: Rect,
    pub fit: f32,
    pub limit: f32,
    size: Vec2,
}

impl Projection {
    pub fn new(area: Rect, size: (usize, usize), pixel_scale: f32) -> Self {
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let fit = (area.w.max(1.) / w)
            .min(area.h.max(1.) / h)
            .min(8192. / (w.max(h) * pixel_scale));
        let size = Vec2::new(w * fit, h * fit);
        let limit = (8192. / (size.x.max(size.y) * pixel_scale)).clamp(1., 8.);
        Self {
            area,
            size,
            fit: fit * pixel_scale,
            limit,
        }
    }

    pub fn constrain(&self, mut pose: Pose) -> Pose {
        let limit = |extent: f32, viewport: f32| ((extent * pose.zoom - viewport) * 0.5).max(0.);
        let x = limit(self.size.x, self.area.w);
        let y = limit(self.size.y, self.area.h);
        pose.pan.x = pose.pan.x.clamp(-x, x);
        pose.pan.y = pose.pan.y.clamp(-y, y);
        pose
    }

    pub fn rect(&self, pose: Pose) -> Rect {
        let p = self.constrain(pose);
        let mut r = self.area.center_box(
            (self.size.x * p.zoom).max(1.),
            (self.size.y * p.zoom).max(1.),
        );
        r.x += p.pan.x;
        r.y += p.pan.y;
        r
    }

    pub fn focused(&self, pose: Pose, zoom: f32, point: Vec2) -> Pose {
        let zoom = zoom.clamp((1. / self.fit).min(0.25), self.limit);
        let anchor = point.sub(self.area.center());
        self.constrain(Pose {
            zoom,
            pan: anchor.add(pose.pan.sub(anchor).scale(zoom / pose.zoom)),
        })
    }
}

#[derive(Default)]
pub(super) struct Zoom {
    start: Pose,
    pub target: Pose,
    begin: f64,
}

impl Zoom {
    pub fn rest(&mut self, pose: Pose) {
        self.start = pose;
        self.target = pose;
    }

    pub fn restrict(&mut self, p: Projection) {
        for pose in [&mut self.start, &mut self.target] {
            pose.zoom = pose.zoom.min(p.limit);
            *pose = p.constrain(*pose);
        }
    }

    pub fn move_to(&mut self, target: Pose, now: f64, animate: bool) {
        if animate {
            self.start = self.sample(now);
            self.begin = now;
            self.target = target;
        } else {
            self.rest(target);
        }
    }

    pub fn sample(&self, now: f64) -> Pose {
        let t = ((now - self.begin) as f32 / motion::BASE).clamp(0., 1.);
        if t >= 1. || self.start == self.target {
            return self.target;
        }
        let t = Ease::Soft.apply(t);
        Pose {
            zoom: self.start.zoom + (self.target.zoom - self.start.zoom) * t,
            pan: self
                .start
                .pan
                .add(self.target.pan.sub(self.start.pan).scale(t)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointer_anchor_does_not_move_mid_animation() {
        let p = Projection::new(Rect::new(10., 30., 800., 600.), (1600, 1200), 1.);
        let focus = Vec2::new(610., 280.);
        let mut z = Zoom::default();
        z.move_to(p.focused(z.target, 4., focus), 1., true);
        for i in 0..=40 {
            let at = z.sample(1. + i as f64 * 0.01);
            let r = p.rect(at);
            assert!(((focus.x - r.x) / r.w - 0.75).abs() < 0.0001);
            assert!(((focus.y - r.y) / r.h - 250. / 600.).abs() < 0.0001);
        }
        assert_eq!(z.sample(2.).zoom, 4.);
        z.move_to(Pose::default(), 2., false);
        assert_eq!(p.rect(z.sample(2.)), p.area);
    }
    #[test]
    fn edges_and_large_dpi_do_not_expose_empty_margins() {
        let p = Projection::new(Rect::new(0., 0., 1900., 1000.), (3000, 2000), 2.);
        let pose = p.focused(Pose::default(), 100., Vec2::new(-5., -5.));
        let r = p.rect(pose);
        assert!(r.x <= 0. && r.y <= 0.);
        assert!(r.w * 2. <= 8192. && r.h * 2. <= 8192.);
        assert!(r.right() >= 1900. && r.bottom() >= 1000.);
        assert_eq!(
            p.constrain(Pose {
                zoom: 1.,
                pan: Vec2::new(200., 100.)
            }),
            Pose::default()
        );
    }
}
