//! Describe only the content assigned to the APK. The surrounding window,
//! title, trusted controls and status bar belong to Orbita.
use super::*;
use crate::tokens::ThemeMode;
use orbita_apk::{Battery, BatteryStatus, Viewport};
use orbita_mobile::Direction;

impl Packages {
    /// Only a live Activity may request rotation. Package listings, install
    /// dialogs, permission prompts and external handoffs stay upright.
    pub(crate) fn android_rotation(&self, sensed: u16, current: u16) -> u16 {
        let a = &self.android;
        let Page::Running { activity, .. } = &a.page else { return 0 };
        if a.sensor_prompt.is_some() || a.web_prompt.is_some() || a.offer.is_some()
            || a.link.is_some() || a.picker.is_some() || a.visibility.is_some()
            || activity.notification_request().is_some()
            || activity.camera_request().is_some() || activity.media_request().is_some()
        {
            return 0;
        }
        activity.preferred_rotation(sensed, current)
    }
}

impl Android {
    pub(super) fn sync_display(&mut self, cx: &AppCx, main: Rect) {
        let running = match &self.page {
            Page::Running { activity, .. } => Some(activity),
            _ => None,
        };
        let (area, width, _) = runner::viewport(cx, main, running);
        let (width, height) = if self.web.is_some() {
            let design = cx.ui.views.packages;
            (main.w, (main.h - design.control - design.gap).max(1.))
        } else {
            (width, area.h)
        };
        let viewport = Viewport::from_window(
            width,
            height,
            cx.ui.p.scale,
            cx.ui.theme.mode == ThemeMode::Dark,
        )
        .map(|v| v.with_drawing_inset(cx.ui.views.packages.inset));
        let vibrator = cx.stats.devices.vibrator.map(|motor| orbita_apk::Vibrator {
            variable: motor.variable,
        });
        let battery = cx.stats.devices.battery.and_then(|sample| {
            let status = match sample.direction {
                Direction::Charging => BatteryStatus::Charging,
                Direction::Discharging => BatteryStatus::Discharging,
                Direction::Idle => BatteryStatus::Idle,
                Direction::Unknown => BatteryStatus::Unknown,
            };
            Battery::new(sample.percent, status)
        });
        match &mut self.page {
            Page::Review { package, .. } => {
                package.set_viewport(viewport);
                package.set_battery(battery);
                package.set_vibrator(vibrator);
                package.set_network(cx.sys.android_network());
            }
            Page::TextShare(panel) => {
                panel.set_environment(viewport, battery, cx.sys.android_network())
            }
            Page::Running { activity, .. } => {
                activity.set_viewport(viewport);
                activity.set_battery(battery);
                activity.set_vibrator(vibrator);
                activity.set_network(cx.sys.android_network());
            }
            _ => {}
        }
    }

    /// Observe the final stable geometry instead of invoking an application
    /// while the compositor is still interpolating or a pointer is held.
    pub(super) fn notify_configuration(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return Ok(());
        };
        let Some(target) = activity.configuration_target() else {
            editors.display_pending = None;
            return Ok(());
        };
        let now = cx.ui.now;
        if editors.menu_scroll.is_some()
            || !cx.focused
            || !now.is_finite()
            || self.web.is_some()
            || self.link.is_some()
            || self.offer.is_some()
            || self.web_prompt.is_some()
            || cx.ui.active.is_some()
            || cx.ui.input.buttons.0 != 0
            || cx.ui.left_released()
        {
            editors.display_pending = None;
            return Ok(());
        }
        let since = match editors.display_pending {
            Some((value, since)) if value == target && since <= now => since,
            _ => {
                editors.display_pending = Some((target, now));
                now
            }
        };
        if now - since < 0.08 || now < self.armed_at {
            cx.ui.anims.mark_active();
            return Ok(());
        }
        editors.display_pending = None;
        if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .is_none()
        {
            return Err(Error::Changed);
        }
        let replace = activity.configuration_recreates();
        if activity.configuration_changed()? {
            if replace {
                *editors = Default::default();
                self.sequence = self.sequence.wrapping_add(1);
                cx.ui.focus = None;
                cx.ui.hide_keyboard = true;
            }
            if activity.needs_save() {
                cx.sys.android_save(activity)?;
            }
        }
        Ok(())
    }
}

impl Android {
    // An Activity retained by the task switcher may have been updated or
    // removed. Check the original installation before dispatching any DEX.
    pub(super) fn visibility_changed(
        &mut self,
        sys: &dyn SystemPort,
        foreground: bool,
        close: bool,
    ) -> Result<(), Error> {
        let Page::Running { activity, .. } = &mut self.page else {
            return Ok(());
        };
        if activity.depth() == 0 || (!close && foreground == activity.resumed()) {
            return Ok(());
        }
        if activity.has_lifecycle_callbacks()
            && self
                .receiver
                .as_ref()
                .and_then(|r| r.current_id(sys))
                .is_none()
        {
            activity.revoke_sensors();
            return Err(Error::Changed);
        }
        if close {
            activity.dismiss()?;
        } else if foreground {
            activity.resume_foreground()?;
        } else {
            activity.pause()?;
        }
        Ok(())
    }

    pub(super) fn resume_if_focused(&mut self, cx: &AppCx) {
        if cx.focused
            && let Err(error) = self.visibility_changed(cx.sys, true, false)
        {
            self.set(Page::Failed(error));
        }
    }
}

impl Packages {
    /// Called by the trusted window manager, including when Home or Lock
    /// skips rendering the outgoing surface. A transient shade keeps focus.
    pub(crate) fn leave_android(&mut self, sys: &dyn SystemPort, close: bool) {
        self.revoke_drop();
        if let Err(error) = self.android.visibility_changed(sys, false, close) {
            self.android.set(Page::Failed(error));
        }
    }

    /// Only an actual resumed Activity can ask to prevent passive dimming.
    pub(crate) fn android_keeps_screen_on(&self) -> bool {
        matches!(&self.android.page, Page::Running {activity, ..} if activity.keeps_screen_on())
    }
}
