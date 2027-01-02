//! A signed foreground Activity gets at most one launch-scoped sensor grant.
//! No input file, coordinate fix, proximity reading, or physical key crosses
//! the bridge. Timestamp and source identity are supplied by the device hub.
use super::*;
use orbita_apk::{
    SensorChannels, SensorKind, SensorSample, SensorSource, Signature, VisiblePackage,
};

pub(super) struct Consent {
    started: f64,
    device: SensorSource,
    detail: String,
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
    SensorSample::from_channels(
        source.session,
        source.ms,
        SensorChannels {
            acceleration: sample.acceleration,
            lux: sample.lux,
            gyro: sample.gyro,
            magnetic: sample.magnetic,
            distance_mm: sample.distance_mm,
            temperature: sample.temperature,
            pressure: sample.pressure,
            humidity: sample.humidity,
        },
    )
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
        // Resolve the exact immutable channel set once. Never hide a new
        // channel behind consent for an earlier device inventory.
        let lang = cx.settings.language;
        let mut detail = String::from(lang.text(
            "Пока окно активно, разрешить приложению считывать ",
            "While this window is active, allow the app to read ",
        ));
        let count = device.channels().count();
        for (i, channel) in device.channels().enumerate() {
            if i > 0 {
                detail.push_str(if i + 1 == count {
                    lang.text(" и ", " and ")
                } else {
                    ", "
                });
            }
            detail.push_str(match channel {
                SensorKind::Acceleration => lang.text("ускорение", "acceleration"),
                SensorKind::Light => lang.text("освещённость", "light"),
                SensorKind::Gyroscope => lang.text("скорость вращения", "angular velocity"),
                SensorKind::MagneticField => lang.text("магнитное поле", "magnetic field"),
                SensorKind::Proximity => lang.text("расстояние", "proximity"),
                SensorKind::Pressure => lang.text("давление", "pressure"),
                SensorKind::Humidity => lang.text("влажность", "humidity"),
                SensorKind::Temperature => lang.text("температуру воздуха", "air temperature"),
            });
        }
        detail.push('?');
        Self {
            started: cx.ui.now,
            detail,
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
        let answer = permission::Sheet {
            heading: lang.text("Датчики", "Sensors"),
            detail: &prompt.detail,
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
        // The current frame has not been laid out yet. A sample on its
        // own must not turn the idle heartbeat into full-rate rendering.
        if activity.sensor_changed(sample)? && activity.needs_save() {
            cx.sys.android_save(activity)?;
        }
        Ok(())
    }
}
