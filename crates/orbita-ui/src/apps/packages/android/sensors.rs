//! A signed foreground Activity gets at most one launch-scoped sensor grant.
//! No input file, coordinate fix, proximity reading, or physical key crosses
//! the bridge. Timestamp and source identity are supplied by the device hub.
use super::*;
use orbita_apk::{SensorSample, SensorSource, Signature, VisiblePackage};

pub(super) struct Consent {
    started: f64,
    device: SensorSource,
    catalog: Option<Vec<VisiblePackage>>,
}

pub(super) enum Decision {
    Allow(SensorSource),
    Decline,
}

fn reading(cx: &AppCx) -> Option<SensorSample> {
    let devices = &cx.stats.devices;
    let source = devices.sensor_stamp?;
    let sample = devices.sensors?;
    let now = (cx.stats.uptime * 1000.) as u64;
    if !cx.stats.uptime.is_finite() || now.checked_sub(source.ms)? > 1600 {
        return None;
    }
    SensorSample::new(source.session, source.ms, sample.acceleration, sample.lux)
}

impl Consent {
    pub(super) fn open(
        cx: &mut AppCx,
        device: SensorSource,
        catalog: Option<Vec<VisiblePackage>>,
    ) -> Self {
        cx.ui.active = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
        cx.ui.anims.mark_active();
        Self {
            started: cx.ui.now,
            device,
            catalog,
        }
    }
}

impl Android {
    pub(super) fn sensor_source(cx: &AppCx) -> Option<SensorSource> {
        reading(cx).map(SensorSample::source)
    }

    pub(super) fn revoke_sensors(&mut self) {
        if self.sensor_prompt.take().is_some() {
            self.sequence = self.sequence.wrapping_add(1);
        }
        if let Page::Running { activity, .. } = &mut self.page {
            activity.revoke_sensors();
        }
    }

    pub(super) fn sensor_consent_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        let Some(prompt) = &self.sensor_prompt else {
            return false;
        };
        let current = Self::sensor_source(cx).filter(|s| s.continues(prompt.device));
        if !cx.focused || !(0.0..60.).contains(&(cx.ui.now - prompt.started)) || current.is_none() {
            self.revoke_sensors();
            self.armed_at = cx.ui.now + 0.35;
            return true;
        }
        let Page::Review {
            package,
            source,
            target,
            installed: true,
            deleting: false,
            ..
        } = &self.page
        else {
            self.revoke_sensors();
            return true;
        };
        if target.is_none() || *target != cx.sys.share_snapshot(source) {
            self.set(Page::Failed(Error::Changed));
            return true;
        }
        let Signature::V2(cert) = package.signature() else {
            self.set(Page::Failed(Error::SignerInvalid));
            return true;
        };
        let lang = cx.settings.language;
        let detail = match (prompt.device.acceleration(), prompt.device.light()) {
            (true, true) => lang.text(
                "Разрешить доступ к ускорению и освещённости, пока окно активно?",
                "Allow acceleration and light readings while this window is active?",
            ),
            (true, false) => lang.text(
                "Разрешить доступ к акселерометру, пока окно активно?",
                "Allow acceleration readings while this window is active?",
            ),
            _ => lang.text(
                "Разрешить доступ к освещённости, пока окно активно?",
                "Allow light readings while this window is active?",
            ),
        };
        let answer = permission::Sheet {
            heading: lang.text("Датчики", "Sensors"),
            detail,
            confirm: lang.text("Разрешить", "Allow"),
            icon: Icon::ICompass,
            controls: ["sensor-cancel", "sensor-allow", "sensor-wait"],
            camera: None,
            entered: prompt.started,
        }
        .render(cx, body, &package.info().id, &cert, self.sequence);
        if let Some(allow) = answer
            && let Some(prompt) = self.sensor_prompt.take()
        {
            cx.ui.active = None;
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
            cx.ui.anims.mark_active();
            self.sequence = self.sequence.wrapping_add(1);
            let decision = match (allow, current) {
                (true, Some(device)) => Decision::Allow(device),
                _ => Decision::Decline,
            };
            if let Err(e) = self.confirm_with_sensors(cx, prompt.catalog, Some(decision)) {
                self.set(Page::Failed(e));
            }
        }
        true
    }

    pub(super) fn poll_sensors(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return Ok(());
        };
        if !activity.sensor_access() {
            return Ok(());
        }
        if !cx.focused {
            activity.revoke_sensors();
            return Ok(());
        }
        let Some(sample) = reading(cx) else {
            activity.revoke_sensors();
            return Ok(());
        };
        activity.sync_sensors(Some(sample.source()));
        if !activity.sensor_access()
            || !cx.ui.now.is_finite()
            || cx.ui.now < self.armed_at
            || self.web.is_some()
            || self.web_prompt.is_some()
            || self.link.is_some()
            || self.offer.is_some()
            || self.visibility.is_some()
            || self.picker.is_some()
            || editors.menu_scroll.is_some()
            || cx.ui.active.is_some()
            || cx.ui.input.buttons.0 != 0
            || cx.ui.left_released()
            || !activity.sensor_due(sample)
        {
            return Ok(());
        }
        // No lookup on a frame containing only cached measurements.
        if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .is_none()
        {
            activity.revoke_sensors();
            return Err(Error::Changed);
        }
        if activity.sensor_changed(sample)? {
            if activity.needs_save() {
                cx.sys.android_save(activity)?;
            }
            cx.ui.anims.mark_active();
        }
        Ok(())
    }
}
