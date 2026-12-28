//! Pose of the live program during an icon launch and an interactive return.
//! Reversals start at the last painted pose. No screenshot of the app or
//! document copy is used to drive a launch or a return to the home screen.
use super::*;
use crate::anim::Tween;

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

#[derive(Clone, Copy)]
struct Entry {
    id: u64,
    from: Pose,
    card: bool,
}

#[derive(Default)]
pub(super) struct Motion {
    origin: Option<(u64, Anchor)>,
    last: Option<(u64, Pose)>,
    exit: Option<Return>,
    entry: Option<Entry>,
    lift: Option<Tween>,
}

impl Motion {
    pub(super) fn recent_origin(&self, id: u64) -> Option<(u64, Pose)> {
        self.last.filter(|t| t.0 == id)
    }
    pub(super) fn resuming(&self) -> bool {
        self.entry.is_some_and(|entry| entry.card)
    }
    pub(super) fn resume(&mut self, id: u64, area: Rect, card: Rect, radius: f32) {
        let scale = (card.w / area.w.max(1.)).clamp(0.05, 1.);
        self.cancel();
        self.entry = Some(Entry {
            id,
            from: Pose {
                scale,
                offset: card.center().sub(area.center()),
                opacity: 1.,
                corner: radius / scale,
                crop: 0.,
            },
            card: true,
        });
    }
    /// A second tap on the same tile reverses the visible return. The grid
    /// behind it stays visible, unlike when expanding a card from Recents.
    pub(super) fn reopen(&mut self, ui: &mut Ui, area: Rect, id: u64, from: Pose, duration: f32) -> Pose {
        self.cancel();
        self.entry = Some(Entry { id, from, card: false });
        let remaining = 1. - from.scale.min(from.opacity);
        ui.anims.start(win_key(id, 1), 0., 1., duration * remaining, Ease::Out, ui.now);
        self.entering(ui, area, id, None, 0.)
    }
    pub fn launched(&mut self, id: u64, origin: Vec2) {
        self.cancel();
        self.origin = Some((id, Anchor::point(origin)));
    }
    pub fn tile(&mut self, id: u64, tile: Rect, radius: f32) {
        self.cancel();
        self.origin = Some((
            id,
            Anchor {
                center: tile.center(),
                side: tile.w.min(tile.h),
                radius,
            },
        ));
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
    // The phone has only one live lift. Drop it on a committed gesture or
    // a change of owner instead of keeping a per-window animation alive.
    fn lift(&mut self, ui: &mut Ui, id: u64, drag: Option<f32>, duration: f32) -> f32 {
        if !ui.look.animations {
            self.lift = None;
            return 0.;
        }
        let value = drag.unwrap_or(0.);
        if let Some(lift) = &mut self.lift
            && self.last.is_some_and(|last| last.0 == id)
            && (drag.is_none() || lift.to == 0.)
        {
            // Regrabbing a cancelled swipe keeps its current lift until the
            // new drag catches up. Never restart a running return to zero.
            lift.retarget(0., ui.now, duration * ui.anims.speed, Ease::Out);
            let pending = lift.value(ui.now);
            if !lift.done(ui.now) && pending > value {
                ui.anims.mark_active();
                return pending;
            }
        }
        // In uninterrupted contact even zero is a direct sample.
        self.lift = (value > 0.).then_some(Tween::fixed(value));
        value
    }
    pub(super) fn entering(
        &mut self, ui: &mut Ui, area: Rect, id: u64, drag: Option<f32>, cancel_duration: f32,
    ) -> Pose {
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
        let lift = self.lift(ui, id, drag, cancel_duration);
        let pose = if let Some(entry) = self.entry.filter(|e| e.id == id && target < 1.) {
            entry.from.toward(Pose::at(area, self.source(id, area), 1., lift), target)
        } else {
            self.entry = None;
            Pose::at(area, self.source(id, area), target, lift)
        };
        self.last = Some((id, pose));
        pose
    }
    pub fn returning(&mut self, id: u64, now: f64, duration: f32) {
        self.cancel();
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
        self.entry = None;
        self.exit = None;
        self.lift = None;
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
            motion.entering(&mut ui, area, 8, None, motion::FAST);
            motion.returning(8, 0., 0.);
            assert!(motion.leaving(&mut ui, area).is_none());
        }
    }

    #[test]
    fn lifting_tracks_the_finger_in_both_directions_and_only_eases_after_release() {
        use crate::ui::MotionPace;
        let area = Rect::new(0., TOP, 480., 936.);
        let mut ui = Ui::new();
        let duration = 0.4;
        for (pace, hz) in [(MotionPace::Fast, 30), (MotionPace::Standard, 60), (MotionPace::Calm, 120)] {
            let mut m = Motion::default();
            let full = m.entering(&mut ui, area, 1, None, duration);
            ui.anims.speed = pace.factor();
            for sample in [0.5, 0.2, 0., 0.1] {
                let actual = m.entering(&mut ui, area, 1, Some(sample), duration);
                assert_eq!(actual, Pose::at(area, m.source(1, area), 1., sample));
            }
            let (_, last) = m.recent_origin(1).unwrap();
            assert_eq!(m.entering(&mut ui, area, 1, None, duration), last);
            assert!(ui.anims.take_active());
            // Retiming the next gesture must not change this release midway.
            let elapsed = f64::from(duration * pace.factor());
            ui.anims.speed = 1.;
            let start = ui.now;
            for frame in 1..=hz / 10 {
                ui.now = start + f64::from(frame) / f64::from(hz);
                let p = m.entering(&mut ui, area, 1, None, duration);
                let progress = Ease::Out.apply(((ui.now - start) / elapsed) as f32);
                let expected = last.toward(full, progress);
                assert!((p.scale - expected.scale).abs() < 0.00001);
                assert!((p.offset.y - expected.offset.y).abs() < 0.0001);
            }
            ui.now = start + elapsed + 0.001;
            assert_eq!(m.entering(&mut ui, area, 1, None, duration), full);
            assert!(m.lift.is_none());
        }
    }

    #[test]
    fn regrabbing_during_cancellation_preserves_the_pose_until_the_drag_catches_up() {
        let area = Rect::new(0., TOP, 480., 936.);
        let mut ui = Ui::new();
        let mut m = Motion::default();
        let full = m.entering(&mut ui, area, 1, None, 0.4);
        m.entering(&mut ui, area, 1, Some(0.6), 0.4);
        m.entering(&mut ui, area, 1, None, 0.4);
        ui.now = 0.032;
        let easing = m.entering(&mut ui, area, 1, None, 0.4);
        assert!(easing.scale < full.scale);
        assert_eq!(m.entering(&mut ui, area, 1, Some(0.), 0.4), easing);
        ui.now = 0.1;
        let lifted = m.entering(&mut ui, area, 1, Some(0.7), 0.4);
        assert_eq!(lifted, Pose::at(area, m.source(1, area), 1., 0.7));
        assert_eq!(m.entering(&mut ui, area, 1, Some(0.), 0.4), full);
    }

    #[test]
    fn lift_state_never_follows_a_hidden_window_or_replays_when_motion_is_enabled() {
        let mut ui = Ui::new();
        let mut m = Motion::default();
        let area = Rect::new(0., TOP, 480., 936.);
        let full = m.entering(&mut ui, area, 1, None, 0.2);
        m.entering(&mut ui, area, 1, Some(0.7), 0.2);
        assert_eq!(m.entering(&mut ui, area, 2, None, 0.2), full);
        assert_eq!(m.entering(&mut ui, area, 1, None, 0.2), full);
        m.entering(&mut ui, area, 1, Some(0.7), 0.);
        assert_eq!(m.entering(&mut ui, area, 1, None, 0.), full);
        m.entering(&mut ui, area, 1, Some(0.7), 0.2);
        m.entering(&mut ui, area, 1, None, 0.2);
        ui.look.animations = false;
        assert_eq!(m.entering(&mut ui, area, 1, None, 0.2), full);
        ui.look.animations = true;
        assert_eq!(m.entering(&mut ui, area, 1, None, 0.2), full);
    }

    #[test]
    fn reversing_home_keeps_crop_opacity_and_radius_then_can_turn_back_again() {
        let area = Rect::new(0., TOP, 480., 936.);
        let tile = Rect::new(35., 450., 75., 75.);
        let mut ui = Ui::new();
        let mut m = Motion::default();
        m.tile(8, tile, 0.24);
        m.entering(&mut ui, area, 8, Some(0.6), motion::FAST);
        m.returning(8, 0., 0.4);
        ui.now = 0.2;
        let (_, midway) = m.leaving(&mut ui, area).unwrap();
        assert!(midway.crop > 0. && midway.opacity > 0. && midway.opacity < 1.);
        m.tile(8, tile, 0.24);
        ui.anims.speed = 1.4;
        assert_eq!(m.reopen(&mut ui, area, 8, midway, 0.5), midway);
        assert!(!m.resuming());
        let duration = 0.5 * (1. - midway.scale.min(midway.opacity)) * ui.anims.speed;
        ui.now += f64::from(duration) * 0.5;
        let again = m.entering(&mut ui, area, 8, None, motion::FAST);
        assert!(again.scale > midway.scale && again.scale < 1.);
        assert!(again.opacity > midway.opacity && again.crop < midway.crop);
        m.returning(8, ui.now, 0.36);
        assert_eq!(m.leaving(&mut ui, area), Some((8, again)));
        let full = m.reopen(&mut ui, area, 8, again, 0.);
        assert_eq!(full, Pose::at(area, m.source(8, area), 1., 0.));
        assert!(m.leaving(&mut ui, area).is_none());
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
        let last = m.entering(&mut ui, r, 11, Some(0.6), motion::FAST);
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
