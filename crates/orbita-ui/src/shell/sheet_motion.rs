//! One transition per modal. Replacing a prompt drops its motion with it.
use super::{Ease, Ui};
use crate::anim::Tween;

pub(super) struct SheetMotion {
    pub(super) opened: f64,
    track: Option<Tween>,
}

impl SheetMotion {
    pub(super) fn new(opened: f64) -> Self {
        Self {
            opened,
            track: None,
        }
    }

    /// Sample the pace once on each leg. A completed exit removes the modal.
    pub(super) fn level(
        &mut self,
        ui: &mut Ui,
        duration: f32,
        closing: Option<f64>,
        exit_ratio: f32,
    ) -> Option<f32> {
        let duration = duration * ui.look.motion_factor();
        if duration <= 0. {
            self.track = Some(Tween::fixed(1.));
            return closing.is_none().then_some(1.);
        }
        let track = self.track.get_or_insert(Tween {
            from: 0.,
            to: 1.,
            start: self.opened,
            duration,
            ease: Ease::Out,
        });
        if let Some(start) = closing
            && track.to != 0.
        {
            // Escape or a withdrawn offer can interrupt the entrance.
            let from = track.value(start);
            *track = Tween {
                from,
                to: 0.,
                start,
                duration: duration * exit_ratio * from,
                ease: Ease::Soft,
            };
        }
        if !track.done(ui.now) {
            ui.anims.mark_active();
        } else if closing.is_some() {
            return None;
        }
        Some(track.value(ui.now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::MotionPace;

    #[test]
    fn each_leg_keeps_its_pace_until_the_next_transition() {
        let mut ui = Ui::new();
        let mut sheet = SheetMotion::new(0.);
        ui.look.motion_pace = MotionPace::Fast;
        ui.now = 0.35;
        assert_eq!(
            sheet.level(&mut ui, 1., None, 0.5),
            Some(Ease::Out.apply(0.5))
        );
        assert!(ui.anims.take_active());

        ui.look.motion_pace = MotionPace::Calm;
        ui.now = 0.71;
        assert_eq!(sheet.level(&mut ui, 1., None, 0.5), Some(1.));
        assert!(!ui.anims.take_active());
        ui.now = 1.35;
        assert_eq!(
            sheet.level(&mut ui, 1., Some(1.), 0.5),
            Some(1. - Ease::Soft.apply(0.5))
        );
        assert!(ui.anims.take_active());
        ui.look.motion_pace = MotionPace::Fast;
        ui.now = 1.6;
        assert!(sheet.level(&mut ui, 1., Some(1.), 0.5).is_some());
        assert!(ui.anims.take_active());
        ui.now = 1.71;
        assert_eq!(sheet.level(&mut ui, 1., Some(1.), 0.5), None);
        assert!(!ui.anims.take_active());
    }

    #[test]
    fn interruption_is_continuous_and_replacement_gets_a_fresh_entrance() {
        let mut ui = Ui::new();
        let mut sheet = SheetMotion::new(0.);
        ui.now = 0.1;
        let level = sheet.level(&mut ui, 1., None, 0.65).unwrap();
        assert!(level > 0. && level < 1.);
        assert_eq!(sheet.level(&mut ui, 1., Some(0.1), 0.65), Some(level));
        let mut next = SheetMotion::new(ui.now);
        assert_eq!(next.level(&mut ui, 1., None, 0.65), Some(0.));
        assert!(ui.anims.take_active());
        ui.look.animations = false;
        assert_eq!(sheet.level(&mut ui, 1., Some(0.1), 0.65), None);
        assert_eq!(next.level(&mut ui, 1., None, 0.65), Some(1.));
        ui.look.animations = true;
        assert_eq!(next.level(&mut ui, 1., None, 0.65), Some(1.));
        assert_eq!(next.level(&mut ui, 0., Some(0.1), 0.65), None);
        assert!(!ui.anims.take_active());
    }
}
