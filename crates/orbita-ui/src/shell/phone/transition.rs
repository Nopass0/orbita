//! Pose of the live program during an icon launch and an interactive return.
//! Reversals start at the last painted pose. No screenshot of the app or
//! document copy is used to drive a launch or a return to the home screen.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub scale: f32,
    pub offset: Vec2,
    pub opacity: f32,
    pub corner: f32,
    crop: f32,
}

impl Pose {
    fn at(area: Rect, source: Anchor, k: f32, lift: f32) -> Self {
        let k = k.clamp(0., 1.);
        let lift = lift.clamp(0., 1.);
        let short = area.w.min(area.h).max(1.);
        let initial = (source.side / short).clamp(0.04, 0.75);
        let scale = math::lerp(initial, 1., k) * (1. - 0.22 * lift);
        let offset = source
            .center
            .sub(area.center())
            .scale(1. - k)
            .add(Vec2::new(0., -area.h * 0.085 * lift));
        // Open from the actual pressed tile. Reveal the long dimension
        // progressively, without stretching or reflowing the live content.
        let crop = (1. - k) * (1. - k);
        let radius = source.radius * crop + (1. - crop) * (1. - scale) * 0.37;
        Self {
            scale,
            offset,
            opacity: (k * 2.5).min(1.),
            corner: short * radius.clamp(0., 0.5),
            crop,
        }
    }

    pub(super) fn reveal(self, area: Rect) -> Rect {
        let side = area.w.min(area.h);
        area.center_box(
            area.w - self.crop * (area.w - side),
            area.h - self.crop * (area.h - side),
        )
    }

    fn toward(self, other: Self, k: f32) -> Self {
        let mix = |a: f32, b: f32| math::lerp(a, b, k);
        Self {
            scale: mix(self.scale, other.scale),
            offset: self.offset.add(other.offset.sub(self.offset).scale(k)),
            opacity: mix(self.opacity, other.opacity),
            corner: mix(self.corner, other.corner),
            crop: mix(self.crop, other.crop),
        }
    }

    pub(super) fn grid_visibility(self) -> f32 {
        ((1. - self.scale) * 4.5).clamp(0., 1.)
    }
}

#[derive(Clone, Copy)]
struct Return {
    id: u64,
    from: Pose,
    start: f64,
    duration: f32,
}

#[derive(Clone, Copy)]
struct Anchor {
    center: Vec2,
    side: f32,
    radius: f32,
}

impl Anchor {
    fn point(center: Vec2) -> Self {
        Self {
            center,
            side: 76.,
            radius: 0.24,
        }
    }
}

#[derive(Default)]
pub(super) struct Motion {
    origin: Option<(u64, Anchor)>,
    last: Option<(u64, Pose)>,
    exit: Option<Return>,
    resume: Option<(u64, Pose)>,
}

impl Motion {
    pub(super) fn recent_origin(&self, id: u64) -> Option<(u64, Pose)> {
        self.last.filter(|t| t.0 == id)
    }
    pub(super) fn resuming(&self) -> bool {
        self.resume.is_some()
    }
    pub(super) fn resume(&mut self, id: u64, area: Rect, card: Rect, radius: f32) {
        let scale = (card.w / area.w.max(1.)).clamp(0.05, 1.);
        self.exit = None;
        self.resume = Some((id, Pose {
            scale,
            offset: card.center().sub(area.center()),
            opacity: 1.,
            corner: radius / scale,
            crop: 0.,
        }));
    }
    pub fn launched(&mut self, id: u64, origin: Vec2) {
        self.resume = None;
        self.origin = Some((id, Anchor::point(origin)));
        self.exit = None;
    }
    pub fn tile(&mut self, id: u64, tile: Rect, radius: f32) {
        self.resume = None;
        self.origin = Some((
            id,
            Anchor {
                center: tile.center(),
                side: tile.w.min(tile.h),
                radius,
            },
        ));
        self.exit = None;
    }
    fn source(&self, id: u64, area: Rect) -> Anchor {
        self.origin
            .filter(|(owner, origin)| {
                *owner == id
                    && origin.center.x >= 0.
                    && origin.center.x <= area.right()
                    && origin.center.y >= 0.
                    && origin.center.y <= area.bottom() + BOTTOM
            })
            .map_or_else(|| Anchor::point(area.center()), |s| s.1)
    }
    pub fn entering(&mut self, ui: &mut Ui, area: Rect, id: u64, drag: f32) -> Pose {
        self.exit = None;
        let key = win_key(id, 1);
        let target = if ui.look.animations {
            ui.anims.get(key, ui.now).unwrap_or(1.)
        } else {
            1.
        };
        if target < 1. {
            ui.anims.mark_active();
        }
        let lift = ui.anim(
            id2(id, crate::ui::id("app-lift")),
            if ui.look.animations { drag } else { 0. },
            if drag > 0. { 0. } else { motion::FAST },
            Ease::Out,
        );
        let pose = if let Some((_, card)) = self.resume.filter(|t| t.0 == id && target < 1.) {
            card.toward(Pose::at(area, self.source(id, area), 1., lift), target)
        } else {
            self.resume = None;
            Pose::at(area, self.source(id, area), target, lift)
        };
        self.last = Some((id, pose));
        pose
    }
    pub fn returning(&mut self, id: u64, now: f64, duration: f32) {
        self.resume = None;
        self.exit = None;
        if duration <= 0. {
            return;
        }
        if let Some((_, from)) = self.last.filter(|t| t.0 == id) {
            self.exit = Some(Return {
                id,
                from,
                start: now,
                duration,
            });
        }
    }
    pub fn leaving(&mut self, ui: &mut Ui, area: Rect) -> Option<(u64, Pose)> {
        let state = self.exit?;
        let elapsed = ((ui.now - state.start) as f32 / state.duration).clamp(0., 1.);
        if !ui.look.animations || elapsed >= 1. {
            self.exit = None;
            return None;
        }
        let k = Ease::Soft.apply(elapsed);
        let mut end = Pose::at(area, self.source(state.id, area), 0., 0.);
        end.opacity = state.from.opacity;
        let mut pose = state.from.toward(end, k);
        pose.opacity *= 1. - ((k - 0.52) / 0.48).clamp(0., 1.);
        ui.anims.mark_active();
        Some((state.id, pose))
    }
    pub fn cancel(&mut self) {
        self.resume = None;
        self.exit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_bounds_start_with_the_contact_and_finish_without_crop_or_distortion() {
        for area in [
            Rect::new(0., 50., 480., 936.),
            Rect::new(0., 50., 1040., 376.),
        ] {
            let tile = Rect::new(32., 250., 67., 67.);
            let mut motion = Motion::default();
            motion.tile(8, tile, 0.32);
            let source = motion.source(8, area);
            let mut last = Vec2::ZERO;
            for step in 0..=120 {
                let k = step as f32 / 120.;
                let pose = Pose::at(area, source, k, 0.);
                let rect = pose.reveal(area);
                let size = Vec2::new(rect.w, rect.h).scale(pose.scale);
                assert!(size.x >= last.x && size.y >= last.y);
                last = size;
                if step == 0 {
                    assert!(size.sub(Vec2::new(67., 67.)).length() < 0.001);
                    assert!((pose.corner * pose.scale - 67. * 0.32).abs() < 0.001);
                    assert_eq!(rect.center().add(pose.offset), tile.center());
                }
                if step == 120 {
                    assert_eq!(rect, area);
                    assert_eq!(pose.scale, 1.);
                    assert_eq!(pose.corner, 0.);
                }
            }
            let mut ui = Ui::new();
            ui.look.animations = true;
            motion.entering(&mut ui, area, 8, 0.);
            motion.returning(8, 0., 0.);
            assert!(motion.leaving(&mut ui, area).is_none());
        }
    }

    #[test]
    fn opening_fills_viewport_and_return_starts_where_contact_ended() {
        let r = Rect::new(0., 50., 480., 936.);
        let point = Vec2::new(73., 337.);
        let start = Pose::at(r, Anchor::point(point), 0., 0.);
        assert_eq!(r.center().add(start.offset), point);
        assert_eq!(start.opacity, 0.);
        let end = Pose::at(r, Anchor::point(point), 1., 0.);
        assert_eq!(end.scale, 1.);
        assert_eq!(end.offset, Vec2::ZERO);
        assert_eq!(end.grid_visibility(), 0.);
        let mut m = Motion::default();
        m.launched(11, point);
        let mut ui = Ui::new();
        ui.look.animations = true;
        ui.now = 1.;
        let last = m.entering(&mut ui, r, 11, 0.6);
        assert!(last.scale < end.scale && last.offset.y < 0.);
        m.returning(11, 1., 0.32);
        assert_eq!(m.leaving(&mut ui, r), Some((11, last)));
        ui.now = 1.16;
        let (_, mid) = m.leaving(&mut ui, r).unwrap();
        assert!(mid.scale < last.scale && mid.scale > start.scale);
        ui.look.animations = false;
        assert_eq!(m.leaving(&mut ui, r), None);
    }
}
