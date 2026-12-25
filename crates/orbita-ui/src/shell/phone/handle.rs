//! A single home handle above apps and both shades. Visibility and gesture
//! recognition are independent, so an invisible handle still accepts a swipe.
use super::*;

#[derive(Default)]
pub(super) struct Handle {
    grab: Option<Vec2>,
    travel: Vec2,
    entered: f64,
    from: f32,
    released: Option<f64>,
}

fn smooth(x: f32) -> f32 {
    let v = x.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

impl Handle {
    fn opacity(&self, now: f64, linger: f32, fade: f32) -> f32 {
        if self.grab.is_none() && self.released.is_none() {
            return 0.;
        }
        if fade <= 0. {
            return if self.grab.is_some() { 1. } else { 0. };
        }
        let age = ((now - self.entered) as f32).max(0.);
        let enter = self.from + (1. - self.from) * smooth(age / (fade * 0.42));
        let exit = self
            .released
            .map_or(0., |t| smooth(((now - t) as f32 - linger) / fade));
        enter * (1. - exit)
    }

    fn press(&mut self, at: Vec2, now: f64, linger: f32, fade: f32) {
        self.from = self.opacity(now, linger, fade);
        self.entered = now;
        self.grab = Some(at);
        self.travel = Vec2::ZERO;
        self.released = None;
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, style: skin::Style) {
        let screen = ui.screen();
        let time = ui.now;
        let fade = if ui.look.animations {
            style.indicator_fade
        } else {
            0.
        };
        let linger = style.indicator_linger;
        if ui.left_pressed() && screen.contains(ui.mouse) && ui.mouse.y >= screen.h - BOTTOM {
            self.press(ui.mouse, time, linger, fade);
        }
        if let Some(start) = self.grab {
            if ui.left_released() || ui.input.mouse.is_none() {
                self.grab = None;
                self.released = Some(time);
            } else {
                self.travel = ui.mouse.sub(start);
            }
        }
        let opacity = self.opacity(time, linger, fade);
        if let Some(t) = self.released {
            if fade == 0. || (time - t) as f32 >= linger + fade {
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
                .map_or(1., |t| 1. - smooth((time - t) as f32 / fade))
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
    #[test]
    fn hidden_until_edge_contact_eases_in_and_a_second_finger_resumes_fade() {
        let mut h = Handle::default();
        let opacity = |h: &Handle, t| h.opacity(t, 0.55, 0.3);
        assert_eq!(opacity(&h, 3.), 0.);
        h.press(Vec2::ZERO, 3., 0.55, 0.3);
        assert!((0.1..0.9).contains(&opacity(&h, 3.06)));
        assert_eq!(opacity(&h, 3.3), 1.);
        assert_eq!(opacity(&h, 5.), 1.);
        h.grab = None;
        h.released = Some(5.);
        assert_eq!(opacity(&h, 5.5), 1.);
        let during = opacity(&h, 5.7);
        assert!((0.45..0.55).contains(&during));
        h.press(Vec2::ZERO, 5.7, 0.55, 0.3);
        assert_eq!(opacity(&h, 5.7), during);
        assert_eq!(h.opacity(5.7, 0.55, 0.), 1.);
        h.grab = None;
        h.released = Some(5.9);
        assert_eq!(h.opacity(5.9, 0.55, 0.), 0.);
        assert_eq!(opacity(&h, 7.), 0.);
    }
}
