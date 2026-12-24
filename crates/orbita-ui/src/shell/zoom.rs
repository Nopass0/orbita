//! Preview a logical desktop scale without switching firmware video modes.
use super::*;
use crate::ui::{ButtonKind, ButtonSize};

pub(super) struct Trial {
    percent: u8,
    deadline: f64,
}

pub(crate) fn fits_scale(w: u32, h: u32, percent: u8) -> bool {
    percent == 0
        || (matches!(percent, 100 | 125 | 150 | 175 | 200)
            && w.saturating_mul(100) >= 960 * u32::from(percent)
            && h.saturating_mul(100) >= 600 * u32::from(percent))
}

impl Ui {
    pub(crate) fn fits_all(&self, w: u32, h: u32, percent: u8) -> bool {
        fits_scale(w, h, percent)
            && self.displays.active.extended().all(|s| {
                let r = s.rect();
                fits_scale(r.width as u32, r.height as u32, percent)
            })
    }
}

impl Desktop {
    pub(super) fn preview_scale(&mut self, percent: u8) {
        let lang = self.settings.language;
        if self.ui.displays.previewing() {
            self.notify(Notice::new(
                lang.text("Масштаб", "Scale"),
                lang.text(
                    "Сначала подтвердите или отмените настройку экранов",
                    "Keep or revert the display layout first",
                ),
                Status::Info,
            ));
            return;
        }
        if self.phone.is_some()
            || !self
                .ui
                .fits_all(self.ui.input.width, self.ui.input.height, percent)
        {
            self.notify(Notice::new(
                lang.text("Масштаб", "Scale"),
                lang.text(
                    "Недостаточно места на экране",
                    "Viewport would be too small",
                ),
                Status::Warning,
            ));
            return;
        }
        self.scale_trial = (percent != self.settings.ui_percent).then_some(Trial {
            percent,
            deadline: self.ui.now + 15.,
        });
    }

    pub(super) fn begin_scaled(&mut self, input: &FrameInput) {
        if self.scale_trial.as_ref().is_some_and(|trial| {
            input.time >= trial.deadline
                || input.pressed(Key::Escape)
                || !self.ui.fits_all(input.width, input.height, trial.percent)
        }) {
            self.scale_trial = None;
        }
        let percent = self
            .scale_trial
            .as_ref()
            .map_or(self.settings.ui_percent, |trial| trial.percent);
        if percent == 0
            || self.phone.is_some()
            || !self.ui.fits_all(input.width, input.height, percent)
        {
            self.ui.begin(input);
            return;
        }
        let scale = f32::from(percent) / 100.;
        let factor = input.scale / scale;
        let mut adjusted = input.clone();
        adjusted.scale = scale;
        adjusted.mouse = input.mouse.map(|mouse| mouse.scale(factor));
        for contact in &mut adjusted.touches {
            contact.position = contact.position.scale(factor);
        }
        self.ui.begin(&adjusted);
        if self.sign_in_active() { adjusted.clear_sign_in_input(); }
    }

    pub(super) fn scale_banner(&mut self) {
        let Some(trial) = &self.scale_trial else {
            return;
        };
        let t = self.ui.theme;
        let lang = self.settings.language;
        let seconds = libm::ceil(trial.deadline - self.ui.now) as u8;
        let primary = self.ui.primary_screen();
        let r = self.confirmation_rect().unwrap();
        self.ui.layer(87_000, r);
        self.ui.p.rect_ex(
            r,
            crate::geom::Radii::all(16.),
            Paint::Solid(t.surface_base),
            1.,
            t.accent_line,
        );
        let label = lang.text("Оставить масштаб?", "Keep this scale?");
        self.ui.p.text_in(
            Rect::new(r.x + 18., r.y, 238., r.h),
            &text::TITLE_SM,
            &format!("{label}  ·  {seconds}"),
            t.ink,
            0.,
        );
        let revert = self.ui.button(
            id("scale-no"),
            Rect::new(r.x + 252., r.y + 16., 116., 36.),
            lang.text("Вернуть", "Revert"),
            ButtonKind::Neutral,
            ButtonSize::Md,
            None,
        );
        let keep = self.ui.button(
            id("scale-yes"),
            Rect::new(r.x + 376., r.y + 16., 128., 36.),
            lang.text("Оставить", "Keep"),
            ButtonKind::Primary,
            ButtonSize::Md,
            None,
        );
        if keep.clicked {
            self.settings.ui_percent = trial.percent;
            self.scale_trial = None;
            let main = self.work_area();
            for w in &mut self.windows {
                let display = self.ui.monitor_at(w.rect.center());
                let work = if display == primary { main } else { display };
                w.rect.w = w.rect.w.min(work.w);
                w.rect.h = w.rect.h.min(work.h);
                w.rect.x = w
                    .rect
                    .x
                    .clamp(work.x, (work.right() - w.rect.w).max(work.x));
                w.rect.y = w
                    .rect
                    .y
                    .clamp(work.y, (work.bottom() - w.rect.h).max(work.y));
            }
        } else if revert.clicked {
            self.scale_trial = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::MouseButtons;
    fn frame(d: &mut Desktop, time: f64, down: bool) {
        d.frame(&FrameInput {
            width: 1920,
            height: 1080,
            time,
            scale: 1.,
            mouse: Some(Vec2::new(1230., 132.)),
            buttons: MouseButtons(u8::from(down)),
            ..Default::default()
        });
    }
    #[test]
    fn scaling_preserves_both_contact_ids_in_logical_pixels() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        frame(&mut d, 1., false);
        d.preview_scale(150);
        let finger = |id, x| crate::Touch {
            id,
            position: Vec2::new(x, 132.),
            phase: crate::TouchPhase::Start,
        };
        d.begin_scaled(&FrameInput {
            width: 1920, height: 1080, scale: 1., time: 2.,
            mouse: Some(Vec2::new(1230., 132.)),
            touches: alloc::vec![finger(5,1230.), finger(14,960.)],
            ..Default::default()
        });
        assert_eq!(d.ui.input.touches[0].position, d.ui.mouse);
        assert_eq!(d.ui.input.touches[1].id, 14);
        assert_eq!(d.ui.input.touches[1].position, Vec2::new(640., 88.));
    }

    #[test]
    fn scaling_tracks_pointer_commits_only_on_click_and_times_out() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        frame(&mut d, 1., false);
        d.preview_scale(150);
        frame(&mut d, 2., false);
        assert_eq!(d.ui.screen().w, 1280.);
        assert_eq!(d.ui.mouse, Vec2::new(820., 88.));
        assert_eq!(d.settings.ui_percent, 0);
        frame(&mut d, 17., false);
        assert_eq!(d.ui.screen().w, 1920.);
        d.preview_scale(150);
        frame(&mut d, 18., false);
        frame(&mut d, 18.1, true);
        frame(&mut d, 18.2, false);
        assert_eq!(d.settings.ui_percent, 150);
        assert!(d.scale_trial.is_none());
        d.preview_scale(200);
        assert!(d.scale_trial.is_none());
        assert!(!fits_scale(1024, 768, 125));
        assert!(fits_scale(3840, 2160, 200));
    }
}
