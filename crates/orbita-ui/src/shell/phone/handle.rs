//! A single home handle above apps and both shades. Visibility and gesture
//! recognition are independent, so an invisible handle still accepts a swipe.
use super::*;

#[derive(Default)]
pub(super) struct Handle {
    grab: Option<Vec2>,
    travel: Vec2,
    entered: f64,
    enter_duration: f32,
    from: f32,
    released: Option<(f64, f32)>,
}

fn smooth(x: f32) -> f32 {
    let v = x.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

impl Handle {
    fn opacity(&self, now: f64, linger: f32) -> f32 {
        if self.grab.is_none() && self.released.is_none() {
            return 0.;
        }
        let enter = if self.enter_duration > 0. {
            let age = (now - self.entered) as f32;
            self.from + (1. - self.from) * smooth(age / self.enter_duration)
        } else {
            1.
        };
        let exit = self
            .released
            .map_or(0., |(t, fade)| smooth(((now - t) as f32 - linger) / fade));
        enter * (1. - exit)
    }

    fn press(&mut self, at: Vec2, now: f64, linger: f32, fade: f32) {
        self.from = self.opacity(now, linger);
        self.entered = now;
        self.enter_duration = fade * 0.42;
        self.grab = Some(at);
        self.travel = Vec2::ZERO;
        self.released = None;
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, style: skin::Style) {
        let screen = ui.screen();
        let time = ui.now;
        // Sample each transition at its own start. Linger stays in real seconds.
        let fade = style.indicator_fade * ui.look.motion_factor();
        let linger = style.indicator_linger;
        if fade <= 0. {
            self.enter_duration = 0.;
            self.released = None;
        }
        if ui.left_pressed() && screen.contains(ui.mouse) && ui.mouse.y >= screen.h - BOTTOM {
            self.press(ui.mouse, time, linger, fade);
        }
        if let Some(start) = self.grab {
            if ui.left_released() || lost_contact(ui) {
                self.grab = None;
                self.released = (fade > 0.).then_some((time, fade));
            } else {
                self.travel = ui.mouse.sub(start);
            }
        }
        let opacity = self.opacity(time, linger);
        if let Some((t, duration)) = self.released {
            if (time - t) as f32 >= linger + duration {
                self.released = None;
                return;
            }
            ui.anims.mark_active();
        } else if self.grab.is_some() && opacity < 1. {
            ui.anims.mark_active();
        }
        if opacity < 0.003 {
            return;
        }
        let hold = if fade == 0. {
            0.
        } else {
            self.released
                .map_or(1., |(t, duration)| 1. - smooth((time - t) as f32 / duration))
        };
        let dx = (self.travel.x * 0.12).clamp(-18., 18.) * hold;
        let dy = (-self.travel.y * 0.1).clamp(0., 9.) * hold;
        let h = style.indicator_height;
        let w = (screen.w * style.indicator_width).clamp(88., 166.);
        let bar = Rect::new(0., screen.bottom() - 30., screen.w, 30.)
            .center_box(w * (0.82 + opacity * 0.18) + dy, h)
            .translate(Vec2::new(dx, 3. * (1. - opacity) - dy));
        ui.p.rect(bar, h * 0.5, Paint::Solid(Color::WHITE.fade(opacity)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::MouseButtons, ui::MotionPace};

    fn frame(handle: &mut Handle, ui: &mut Ui, time: f64, down: bool) -> f32 {
        ui.begin(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            mouse: Some(Vec2::new(240., 1020.)),
            time,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
        let style = skin::Style {
            indicator_fade: 0.4,
            indicator_linger: 0.55,
            indicator_height: 5.,
            indicator_width: 0.32,
            ..Default::default()
        };
        handle.draw(ui, style);
        ui.end();
        handle.opacity(time, style.indicator_linger)
    }

    #[test]
    fn entry_and_fade_capture_their_own_pace_but_linger_uses_real_time() {
        let mut ui = Ui::new();
        let mut h = Handle::default();
        ui.look.motion_pace = MotionPace::Fast;
        assert_eq!(frame(&mut h, &mut ui, 1., true), 0.);
        ui.look.motion_pace = MotionPace::Calm;
        // Half of a 400 ms × 0.42 × 0.70 entrance.
        assert!((frame(&mut h, &mut ui, 1.0588, true) - 0.5).abs() < 0.0001);
        assert_eq!(frame(&mut h, &mut ui, 2., false), 1.);
        ui.look.motion_pace = MotionPace::Fast;
        assert_eq!(frame(&mut h, &mut ui, 2.55, false), 1.);
        assert!((frame(&mut h, &mut ui, 2.83, false) - 0.5).abs() < 0.0001);
        assert_eq!(frame(&mut h, &mut ui, 3.12, false), 0.);
        assert!(h.released.is_none());
    }

    #[test]
    fn cancelled_contact_lets_the_indicator_fade_without_a_button_release() {
        use crate::input::{Touch, TouchPhase};
        let mut ui = Ui::new();
        let mut handle = Handle::default();
        frame(&mut handle, &mut ui, 1., true);
        assert!(handle.grab.is_some());
        let position = Vec2::new(240., 780.);
        ui.begin(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time: 1.2,
            mouse: Some(position),
            touches: alloc::vec![Touch { id: 1, position, phase: TouchPhase::Cancel }],
            ..Default::default()
        });
        assert!(!ui.left_released());
        handle.draw(&mut ui, skin::Style {
            indicator_fade: 0.4,
            indicator_linger: 0.55,
            indicator_height: 5.,
            indicator_width: 0.32,
            ..Default::default()
        });
        ui.end();
        assert!(handle.grab.is_none() && handle.released.is_some());
        assert_eq!(frame(&mut handle, &mut ui, 2.2, false), 0.);
    }

    #[test]
    fn toggling_motion_never_replays_an_entry_or_exit() {
        let mut ui = Ui::new();
        let mut h = Handle::default();
        assert_eq!(frame(&mut h, &mut ui, 1., true), 0.);
        ui.look.animations = false;
        assert_eq!(frame(&mut h, &mut ui, 1.01, true), 1.);
        ui.look.animations = true;
        assert_eq!(frame(&mut h, &mut ui, 1.02, true), 1.);
        assert_eq!(frame(&mut h, &mut ui, 1.03, false), 1.);
        ui.look.animations = false;
        assert_eq!(frame(&mut h, &mut ui, 1.04, false), 0.);
        ui.look.animations = true;
        assert_eq!(frame(&mut h, &mut ui, 1.05, false), 0.);
    }

    #[test]
    fn hidden_until_edge_contact_eases_in_and_a_second_finger_resumes_fade() {
        let mut h = Handle::default();
        let opacity = |h: &Handle, t| h.opacity(t, 0.55);
        assert_eq!(opacity(&h, 3.), 0.);
        h.press(Vec2::ZERO, 3., 0.55, 0.3);
        assert!((0.1..0.9).contains(&opacity(&h, 3.06)));
        assert_eq!(opacity(&h, 3.3), 1.);
        assert_eq!(opacity(&h, 5.), 1.);
        h.grab = None;
        h.released = Some((5., 0.3));
        assert_eq!(opacity(&h, 5.5), 1.);
        let during = opacity(&h, 5.7);
        assert!((0.45..0.55).contains(&during));
        h.press(Vec2::ZERO, 5.7, 0.55, 0.3);
        assert_eq!(opacity(&h, 5.7), during);
        h.grab = None;
        h.released = Some((5.9, 0.3));
        assert_eq!(opacity(&h, 7.), 0.);
    }
}
