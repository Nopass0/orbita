//! Optional phone-only passive dimming. This never changes the user's
//! brightness, auto-light gain, lock timer or proximity blanking.
use super::*;

const DIM_AFTER: f64 = 90.;
const DIM_CAP: u8 = 25;

#[derive(Default)]
pub(super) struct Timer {
    last: Option<f64>,
    owner: Option<u64>,
    pointer: Option<Vec2>,
}

impl Timer {
    fn cap(&mut self, input: &FrameInput, now: f64, owner: Option<u64>, keep: bool) -> u8 {
        let active = keep
            || self.owner != owner
            || self.pointer != input.mouse
            || input.buttons.0 != 0
            || !input.touches.is_empty()
            || input.wheel != Vec2::ZERO
            || !input.keys.is_empty()
            || !input.text.is_empty();
        self.pointer = input.mouse;
        self.owner = owner;
        if !now.is_finite() {
            self.last = None;
        } else if active || self.last.is_none_or(|t| now < t) {
            self.last = Some(now);
        }
        if self.last.is_some_and(|t| now - t >= DIM_AFTER) {
            DIM_CAP
        } else {
            100
        }
    }
}

impl Desktop {
    pub(in crate::shell) fn phone_brightness_cap(&mut self) -> u8 {
        if self.phone.is_none() || !self.ui.sensors.preferences.idle_dim || self.sign_in_active() {
            self.ui.sensors.idle = Timer::default();
            return 100;
        }
        let keep = !self.center_open
            && self.focused_index().is_some_and(|index| {
                match &self.windows[index].app {
                    App::Packages(packages) => packages.android_keeps_screen_on(),
                    // Avoid interrupting playback, including silent videos.
                    App::Video(video) => video.keeps_screen_on(),
                    App::Browser(browser) => browser.fullscreen_video(),
                    _ => false,
                }
            });
        self.ui
            .sensors
            .idle
            .cap(&self.ui.input, self.ui.now, self.focused, keep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_foreground_requests_hold_the_timer_and_never_raise_a_low_setting() {
        let mut t = Timer::default();
        let mut frame = FrameInput::default();
        let id = Some(1);
        assert_eq!(t.cap(&frame, 0., id, false), 100);
        assert_eq!(t.cap(&frame, 89.99, id, false), 100);
        assert_eq!(t.cap(&frame, 90., id, false), DIM_CAP);
        assert_eq!(t.cap(&frame, 92., id, false).min(10), 10);
        assert_eq!(t.cap(&frame, 100., id, true), 100);
        assert_eq!(t.cap(&frame, 999., id, true), 100);
        assert_eq!(t.cap(&frame, 1090., id, false), DIM_CAP);
        assert_eq!(t.cap(&frame, 1100., None, false), 100);
        assert_eq!(t.cap(&frame, 1190., None, false), DIM_CAP);
        frame.mouse = Some(Vec2::ZERO);
        assert_eq!(t.cap(&frame, 1191., None, false), 100);
        assert_eq!(t.cap(&frame, 1281., None, false), DIM_CAP);
        frame.text.push('a');
        assert_eq!(t.cap(&frame, 1282., None, false), 100);
        frame.text.clear();
        assert_eq!(t.cap(&frame, -1., None, false), 100);
        assert_eq!(t.cap(&frame, f64::INFINITY, None, false), 100);
    }

    #[cfg(feature = "system")]
    #[test]
    fn dimming_is_opt_in_and_the_preference_survives_reopening() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        assert!(!d.ui.sensors.preferences.idle_dim);
        d.sensor_action("idle on").unwrap();
        assert!(Panel::load(d.sys.as_mut()).preferences.idle_dim);
        assert!(d.sensor_action("idle online").is_err());
        d.sensor_action("idle off").unwrap();
        assert_eq!(
            Panel::load(d.sys.as_mut()).preferences,
            Preferences::default()
        );
    }
}
