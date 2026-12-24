//! Pose of the live program during an icon launch and an interactive return.
//! Reversals start at the last painted pose. No screenshot of the app or
//! copy of its document is retained in the home screen.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub scale: f32,
    pub offset: Vec2,
    pub opacity: f32,
    pub corner: f32,
}

impl Pose {
    fn at(area: Rect, origin: Vec2, k: f32, lift: f32) -> Self {
        let k = k.clamp(0., 1.);
        let lift = lift.clamp(0., 1.);
        let scale = (0.19 + 0.81 * k) * (1. - 0.22 * lift);
        let offset = origin
            .sub(area.center())
            .scale(1. - k)
            .add(Vec2::new(0., -area.h * 0.085 * lift));
        Self {
            scale,
            offset,
            opacity: (k * 2.2).min(1.),
            corner: (1. - scale).min(0.24) * area.w * 0.55,
        }
    }

    fn toward(self, other: Self, k: f32) -> Self {
        let mix = |a: f32, b: f32| math::lerp(a, b, k);
        Self {
            scale: mix(self.scale, other.scale),
            offset: self.offset.add(other.offset.sub(self.offset).scale(k)),
            opacity: mix(self.opacity, other.opacity),
            corner: mix(self.corner, other.corner),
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
}

#[derive(Default)]
pub(super) struct Motion {
    origin: Option<(u64, Vec2)>,
    last: Option<(u64, Pose)>,
    exit: Option<Return>,
}

impl Motion {
    pub fn launched(&mut self, id: u64, origin: Vec2) {
        self.origin = Some((id, origin));
        self.exit = None;
    }
    fn source(&self, id: u64, area: Rect) -> Vec2 {
        self.origin.filter(|s| s.0 == id).map_or(area.center(), |s| s.1)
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
        let pose = Pose::at(area, self.source(id, area), target, lift);
        self.last = Some((id, pose));
        pose
    }
    pub fn returning(&mut self, id: u64, now: f64) {
        if let Some((_, from)) = self.last.filter(|t| t.0 == id) {
            self.exit = Some(Return { id, from, start: now });
        }
    }
    pub fn leaving(&mut self, ui: &mut Ui, area: Rect) -> Option<(u64, Pose)> {
        let state = self.exit?;
        let elapsed = ((ui.now - state.start) as f32 / 0.32).clamp(0., 1.);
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
        self.exit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_fills_viewport_and_return_starts_where_contact_ended() {
        let r = Rect::new(0., 50., 480., 936.);
        let point = Vec2::new(73., 337.);
        let start = Pose::at(r, point, 0., 0.);
        assert_eq!(r.center().add(start.offset), point);
        assert_eq!(start.opacity, 0.);
        let end = Pose::at(r, point, 1., 0.);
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
        m.returning(11, 1.);
        assert_eq!(m.leaving(&mut ui, r), Some((11, last)));
        ui.now = 1.16;
        let (_, mid) = m.leaving(&mut ui, r).unwrap();
        assert!(mid.scale < last.scale && mid.scale > start.scale);
        ui.look.animations = false;
        assert_eq!(m.leaving(&mut ui, r), None);
    }
}
