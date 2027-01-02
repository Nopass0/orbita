//! An APK can request a bounded effect. The foreground window and registered
//! installation determine ownership; the signed DEX cannot forge either.
use super::{Android, AppCx, Page};
use orbita_apk::Vibration;
use orbita_mobile::haptics::Action;

impl Android {
    pub(super) fn vibration_available(cx: &AppCx, app: &orbita_apk::Activity) -> bool {
        cx.focused
            && cx.stats.devices.vibrator.is_some()
            && cx.ui.sensors.accepts_haptics()
            && !cx.settings.dnd
            && app.vibration_access()
    }

    pub(super) fn haptics_ui(&mut self, cx: &mut AppCx) {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return;
        };
        let request = activity.take_vibration();
        let owner = (cx.wid, self.sequence);
        if request.is_none() && !cx.ui.sensors.haptics.owns(owner) {
            return;
        }
        let Some(motor) = cx.stats.devices.vibrator else {
            return;
        };
        if !cx.focused
            || !cx.ui.now.is_finite()
            || cx.ui.now < self.armed_at
            || self.web.is_some()
            || self.web_prompt.is_some()
            || self.visibility.is_some()
            || self.link.is_some()
            || self.offer.is_some()
            || self.picker.is_some()
            || editors.menu_scroll.is_some()
            || activity.depth() == 0
            || activity.camera_request().is_some()
            || activity.media_request().is_some()
            || activity.web_request().is_some()
            || activity.notification_request().is_some()
            || self
                .receiver
                .as_ref()
                .and_then(|r| r.current_id(cx.sys))
                .is_none()
        {
            return;
        }
        let action = request.map(|request| match request {
            Vibration::OneShot { ms, amplitude } => Action::Pulse {
                ms,
                // Like Android, devices without amplitude control use their
                // default intensity instead of pretending to set a level.
                amplitude: amplitude.filter(|_| motor.variable),
            },
            Vibration::Cancel => Action::Cancel,
        });
        cx.ui.sensors.haptics.offer(owner, motor, action);
    }
}
