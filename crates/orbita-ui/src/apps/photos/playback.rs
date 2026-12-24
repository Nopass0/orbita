//! A media clock independent from the animation that moves the viewport.
//! Reduced-motion users see the first frame until choosing Play themselves.
use super::Photos;
use crate::ui::Ui;

#[derive(Default)]
pub(super) struct Playback {
    started: Option<f64>,
    elapsed: f64,
    manual: bool,
}

impl Photos {
    pub(super) fn is_motion(&self) -> bool {
        self.image.as_ref().is_some_and(|p| p.motion.is_some())
    }

    pub(super) fn motion_playing(&self) -> bool {
        self.is_motion() && self.playback.started.is_some()
    }

    pub(super) fn reset_playback(&mut self, ui: &Ui) {
        self.playback = Playback {
            started: (self.is_motion() && ui.look.animations).then_some(ui.now),
            ..Default::default()
        };
    }

    pub(super) fn toggle_playback(&mut self, ui: &mut Ui) {
        let Some(anim) = self.image.as_ref().and_then(|p| p.motion.as_ref()) else {
            return;
        };
        let clock = &mut self.playback;
        clock.manual = true;
        if let Some(start) = clock.started.take() {
            clock.elapsed += (ui.now - start).max(0.);
        } else {
            if !anim.playing(clock.elapsed) {
                clock.elapsed = 0.;
            }
            clock.started = Some(ui.now);
        }
        self.playback_tick(ui);
        ui.anims.mark_active();
    }

    pub(super) fn playback_tick(&mut self, ui: &mut Ui) {
        let Some(picture) = self.image.as_ref() else {
            return;
        };
        let Some(animation) = picture.motion.as_ref() else {
            return;
        };
        let clock = &mut self.playback;
        if !clock.manual && !ui.look.animations {
            clock.started = None;
            clock.elapsed = 0.;
        }
        let elapsed = clock.elapsed + clock.started.map_or(0., |start| (ui.now - start).max(0.));
        let playing = animation.playing(elapsed);
        if let Some(next) = picture.at(elapsed) {
            self.image = Some(next);
        }
        if clock.started.is_some() {
            if playing {
                ui.anims.mark_active();
            } else {
                clock.elapsed = elapsed;
                clock.started = None;
            }
        }
    }
}
