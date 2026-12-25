//! Two independent fingers pan and zoom the same source pixel. Keep the
//! original pair until both lift so a third finger cannot jump the crop.
use super::{
    Photos,
    zoom::{Pose, Projection},
};
use crate::{FrameInput, TouchPhase, Vec2, apps::AppCx};

#[derive(Default)]
pub(super) enum Pinch {
    #[default]
    Idle,
    Pair {
        ids: [u64; 2],
        centre: Vec2,
        span: f32,
        pose: Pose,
    },
    Draining,
}

enum Step {
    None,
    Held,
    Changed(Pose),
    Done,
    Interrupted,
}

impl Pinch {
    fn update(
        &mut self,
        input: &FrameInput,
        projection: Projection,
        current: Pose,
        can_start: bool,
        valid: impl Fn(Vec2) -> bool,
    ) -> Step {
        if input.touches.iter().any(|t| t.phase == TouchPhase::Cancel) {
            *self = Self::Idle;
            return Step::Interrupted;
        }
        if matches!(self, Self::Idle) {
            let mut contacts = input.active_touches();
            let (Some(a), Some(b)) = (contacts.next(), contacts.next()) else {
                return Step::None;
            };
            if !can_start
                || !valid(a.position)
                || !valid(b.position)
                || (a.phase != TouchPhase::Start && b.phase != TouchPhase::Start)
            {
                return Step::None;
            }
            let span = b.position.sub(a.position).length();
            // Never divide by a near-zero baseline. The two hands must move
            // an appreciable distance before the image can fill the screen.
            *self = Self::Pair {
                ids: [a.id, b.id],
                centre: a.position.add(b.position).scale(0.5),
                span,
                pose: current,
            };
        }
        let Self::Pair {
            ids,
            centre,
            span,
            pose,
        } = *self
        else {
            if input.active_touches().next().is_none() {
                *self = Self::Idle;
            }
            return Step::Held;
        };
        let find = |id| {
            input
                .active_touches()
                .find(|touch| touch.id == id)
                .map(|t| t.position)
        };
        let (Some(a), Some(b)) = (find(ids[0]), find(ids[1])) else {
            *self = if input.active_touches().next().is_none() {
                Self::Idle
            } else {
                Self::Draining
            };
            return Step::Done;
        };
        let distance = b.sub(a).length();
        let mid = a.add(b).scale(0.5);
        if span < 10. {
            *self = Self::Pair {
                ids,
                centre: mid,
                span: distance,
                pose,
            };
            return Step::Held;
        }
        let raw = pose.zoom * (distance / span);
        // Damped underzoom springs back to Fit on release. Magnification is
        // always bounded by Projection's 8K render-target limit.
        let scale = if raw < 1. {
            let floor = pose.zoom.min(1.);
            raw.max(floor) - (floor - raw).max(0.) * 0.18
        } else {
            raw
        }
        .clamp(0.15, projection.limit);
        let focus = centre.sub(projection.area.center());
        let pan = mid
            .sub(projection.area.center())
            .add(pose.pan.sub(focus).scale(scale / pose.zoom));
        Step::Changed(projection.constrain(Pose { zoom: scale, pan }))
    }
}

impl Photos {
    pub(crate) fn cancel_contacts(&mut self) {
        self.gesture.pinch = Pinch::Idle;
        self.gesture.start = None;
        self.gesture.hide_at = None;
        self.gesture.double = false;
        self.page.cancel();
        self.browse.hold = None;
        self.browse.stack = Default::default();
    }

    pub(super) fn pinch(
        &mut self,
        cx: &mut AppCx,
        projection: Projection,
        excluded: impl Fn(Vec2) -> bool,
    ) -> bool {
        let id = cx.id("photo-canvas");
        let ui = &mut cx.ui;
        let ready = self.image.is_some()
            && ui.popup.is_none()
            && ui.hovering(projection.area)
            && (ui.active == Some(id) || ui.active.is_none() && ui.left_pressed());
        let step = self.gesture.pinch.update(
            &ui.input,
            projection,
            self.zoom.sample(ui.now),
            ready,
            |p| projection.area.contains(p) && ui.point_uncovered(p) && !excluded(p),
        );
        match step {
            Step::None => return false,
            Step::Interrupted => {
                self.cancel_contacts();
                return true;
            }
            Step::Changed(pose) => self.zoom.rest(pose),
            Step::Done if self.zoom.target.zoom < 1. => {
                self.zoom
                    .move_to(Pose::default(), ui.now, ui.look.animations);
            }
            _ => {}
        }
        ui.capture_gesture(id);
        self.page.cancel();
        self.gesture.start = None;
        self.gesture.hide_at = None;
        self.gesture.double = false;
        self.slide = None;
        if !matches!(step, Step::Held) {
            ui.anims.mark_active();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rect, Touch};
    use TouchPhase::*;

    fn update(pinch: &mut Pinch, list: &[(u64, TouchPhase, f32, f32)], pose: Pose) -> Step {
        let input = FrameInput {
            touches: list
                .iter()
                .map(|&(id, phase, x, y)| Touch {
                    id,
                    phase,
                    position: Vec2::new(x, y),
                })
                .collect(),
            ..Default::default()
        };
        let p = Projection::new(Rect::new(0., 0., 400., 400.), (500, 500), 1.);
        pinch.update(&input, p, pose, true, |point| point.y > 40.)
    }

    #[test]
    fn pinch_anchors_the_midpoint_while_panning_and_ignores_contact_order() {
        let mut pair = Pinch::default();
        let pose = Pose::default();
        let Step::Changed(first) = update(
            &mut pair,
            &[(5, Start, 90., 150.), (7, Start, 210., 150.)],
            pose,
        ) else {
            panic!()
        };
        assert_eq!(first, pose);
        let Step::Changed(second) = update(
            &mut pair,
            &[
                (7, Move, 295., 165.),
                (5, Move, 55., 165.),
                (2, Start, 2., 1.),
            ],
            pose,
        ) else {
            panic!()
        };
        assert_eq!(second.zoom, 2.);
        assert_eq!(second.pan, Vec2::new(75., 65.));
        let Step::Changed(last) = update(
            &mut pair,
            &[(7, Move, 355., 180.), (5, Move, 235., 180.)],
            second,
        ) else {
            panic!()
        };
        assert_eq!(last, pose);
    }

    #[test]
    fn release_does_not_promote_a_third_finger_or_trigger_a_swipe() {
        let mut pair = Pinch::default();
        let mut step =
            |list: &[(u64, TouchPhase, f32, f32)]| update(&mut pair, list, Pose::default());
        assert!(matches!(
            step(&[(4, Start, 66., 100.), (1, Start, 76., 33.)]),
            Step::None
        ));
        assert!(matches!(
            step(&[(4, Stationary, 66., 100.), (8, Start, 166., 100.)]),
            Step::Changed(_)
        ));
        assert!(matches!(
            step(&[
                (4, End, 66., 100.),
                (8, Move, 366., 100.),
                (9, Start, 44., 77.)
            ]),
            Step::Done
        ));
        assert!(matches!(
            step(&[(8, Move, 380., 100.), (9, Move, 44., 75.)]),
            Step::Held
        ));
        assert!(matches!(
            step(&[(8, End, 380., 100.), (9, End, 44., 75.)]),
            Step::Held
        ));
        assert!(matches!(step(&[]), Step::None));
    }

    #[test]
    fn a_near_zero_span_preserves_fit_and_cancellation_releases_the_pair() {
        let mut pair = Pinch::default();
        let mut step =
            |list: &[(u64, TouchPhase, f32, f32)]| update(&mut pair, list, Pose::default());
        assert!(matches!(
            step(&[(4, Start, 90., 100.), (1, Start, 90., 100.)]),
            Step::Held
        ));
        assert!(matches!(
            step(&[(4, Move, 90., 100.), (1, Move, 105., 100.)]),
            Step::Held
        ));
        let Step::Changed(z) = step(&[(4, Move, 20., 100.), (1, Move, 320., 100.)]) else {
            panic!()
        };
        assert_eq!(z.zoom, 8.);
        assert!(matches!(
            step(&[(1, Cancel, 130., 130.)]),
            Step::Interrupted
        ));
        assert!(matches!(step(&[]), Step::None));
    }
}
