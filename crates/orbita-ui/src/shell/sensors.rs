//! Per-login sensor policy. Samples and simulated positions are transient.
//! Only preferences are persisted. The UI never owns a device port.
pub(crate) mod haptics;
mod idle;
use super::*;
use crate::gfx::bitmap::crc32;
use orbita_mobile::{
    Devices, Phase,
    sensors::{Button, Orientation, Snapshot},
};

const PREF: &str = "/home/user/.orbita-sensors";
const STABLE: f64 = 0.18;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Preferences {
    pub automatic: bool,
    pub rotate: bool,
    pub proximity: bool,
    pub haptics: bool,
    pub idle_dim: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic: false,
            rotate: true,
            proximity: true,
            haptics: true,
            idle_dim: false,
        }
    }
}

impl Preferences {
    fn record(self) -> [u8; 12] {
        let mut bytes = *b"OSPR\x01\0\0\0\0\0\0\0";
        bytes[5] = self.automatic as u8 | (self.rotate as u8) << 1 | (self.proximity as u8) << 2;
        // A clear mute bit preserves all existing records byte for byte.
        bytes[5] |= u8::from(!self.haptics) << 3;
        bytes[5] |= u8::from(self.idle_dim) << 4;
        let check = crc32(&bytes[..8]);
        bytes[8..].copy_from_slice(&check.to_le_bytes());
        bytes
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let flags = *bytes.get(5)?;
        let prefs = Self {
            automatic: flags & 1 != 0,
            rotate: flags & 2 != 0,
            proximity: flags & 4 != 0,
            haptics: flags & 8 == 0,
            idle_dim: flags & 16 != 0,
        };
        (prefs.record() == bytes).then_some(prefs)
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    pub preferences: Preferences,
    idle: idle::Timer,
    pub(crate) haptics: haptics::Queue,
    pub orientation: Orientation,
    candidate: Option<(Orientation, f64)>,
    ticket: Option<u8>,
    near: bool,
    wait_release: bool,
    pub gain: u8,
    changed_volume: Option<f64>,
    // Do not keep retrying a modeset on a low-memory device.
    deferred: Option<u16>,
}

impl Panel {
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        let muted = Preferences { haptics: false, ..Default::default() };
        Self {
            preferences: match sys.read_optional(PREF, 12) {
                Ok(None) => Preferences::default(),
                Ok(Some(bytes)) => Preferences::read(&bytes).unwrap_or(muted),
                Err(_) => muted,
            },
            gain: 100,
            ..Self::default()
        }
    }

    fn store(&mut self, sys: &mut dyn SystemPort, next: Preferences) -> Result<(), String> {
        if self.preferences == next {
            return Ok(());
        }
        if let Some(bytes) = sys.read_optional(PREF, 12)?
            && Preferences::read(&bytes).is_none()
        {
            return Err("invalid sensor preferences".into());
        }
        sys.write_file(PREF, &next.record())?;
        self.preferences = next;
        self.deferred = None;
        Ok(())
    }

    fn orient(&mut self, sensor: Option<Snapshot>, now: f64) {
        let Some(s) = sensor.filter(|s| s.acceleration.is_some()) else {
            self.candidate = None;
            self.orientation = Orientation::Portrait;
            return;
        };
        let reading = s.orientation(self.orientation);
        if reading == self.orientation {
            self.candidate = None;
            return;
        }
        match self.candidate {
            Some((o, t)) if o == reading && now >= t => {
                if now - t >= STABLE {
                    self.orientation = o;
                    self.candidate = None;
                }
            }
            _ => self.candidate = Some((reading, now)),
        }
    }

    fn update(&mut self, live: Devices, phone: bool, pressed: bool, time: f64) -> Option<Button> {
        let sample = live.sensors.unwrap_or_default();
        self.gain = if self.preferences.automatic {
            sample.illumination()
        } else {
            100
        };
        self.orient(live.sensors, time);
        let connected = live
            .radio
            .and_then(|r| r.call)
            .is_some_and(|c| c.phase == Phase::Active);
        let near = phone && self.preferences.proximity && connected && sample.near(self.near);
        // Returning from the ear must not place a tap or release an old gesture.
        self.wait_release = near || self.wait_release && pressed;
        self.near = near;
        if live.sensors.is_none() {
            self.ticket = None;
        }
        let (ticket, button) = sample.button?;
        (self.ticket.replace(ticket) != Some(ticket)).then_some(button)
    }

    pub(crate) fn effective(&self, slider: u8) -> u8 {
        ((u16::from(slider.min(100)) * u16::from(self.gain) + 50) / 100) as u8
    }

    // Estimate the changing light direction in display coordinates. Filter
    // out impacts and free-fall. Quantizing before easing keeps an idle
    // sensor from invalidating every icon because of one noisy milli-g.
    fn light(sample: Option<Snapshot>, degrees: u16) -> f32 {
        let Some([x, y, z]) = sample.and_then(|s| s.acceleration) else {
            return 0.;
        };
        let (x, y, z) = (f32::from(x), f32::from(y), f32::from(z));
        if !(480_000.0..=1_820_000.).contains(&(x * x + y * y + z * z)) {
            return 0.;
        }
        let across = match degrees {
            90 => y,
            180 => -x,
            270 => -y,
            _ => x,
        };
        let signal = across * 0.79 + z * 0.38;
        libm::roundf(signal / 24.).clamp(-38., 38.) * 0.024
    }

    fn rotation(&self) -> u16 {
        match self.orientation {
            Orientation::Portrait => 0,
            Orientation::RightUp => 90,
            Orientation::Inverted => 180,
            Orientation::LeftUp => 270,
        }
    }
}

impl Desktop {
    pub(super) fn sensor_command(&mut self, owner: Option<u64>, args: &str) {
        let result = self.sensor_action(args);
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner)
            && let App::Terminal(t) = &mut w.app
        {
            let ok = result.is_ok();
            t.command_result(result.unwrap_or_else(|s| s), ok);
        } else if let Err(e) = result {
            self.notify(Notice::new(
                self.settings.language.text("Датчики", "Sensors"),
                &e,
                Status::Warning,
            ));
        }
    }

    fn sensor_action(&mut self, args: &str) -> Result<String, String> {
        let words: Vec<_> = args.split_ascii_whitespace().collect();
        let mut p = self.ui.sensors.preferences;
        match words.as_slice() {
            [] | ["status"] => {}
            ["show"] => {
                self.open(AppKind::Monitor, Some("sensors"));
            }
            ["light", mode @ ("auto" | "manual")] => p.automatic = *mode == "auto",
            ["rotation", mode @ ("auto" | "lock")] => p.rotate = *mode == "auto",
            ["proximity", mode @ ("on" | "off")] => p.proximity = *mode == "on",
            ["haptics", mode @ ("on" | "off")] => p.haptics = *mode == "on",
            ["idle", mode @ ("on" | "off")] => p.idle_dim = *mode == "on",
            _ => {
                return Err(
                    "sensors [show|status|light auto|manual|rotation auto|lock|proximity on|off|haptics on|off|idle on|off]"
                        .into(),
                );
            }
        }
        self.ui.sensors.store(self.sys.as_mut(), p)?;
        self.ui.anims.mark_active();
        let sample = self.stats.devices.sensors;
        let data = sample.unwrap_or_default();
        let gain = if p.automatic {
            data.illumination()
        } else {
            100
        };
        // Never include a coordinate fix in terminal history or log output.
        Ok(format!(
            "sensors {} light={} gain={gain}% rotation={} proximity={} lux={} mm={} location={} haptics={} vibrator={} idle={}",
            if sample.is_some() { "online" } else { "absent" },
            if p.automatic { "auto" } else { "manual" },
            if p.rotate { "auto" } else { "lock" },
            if p.proximity { "on" } else { "off" },
            data.lux.map_or_else(|| "-".into(), |n| format!("{n}")),
            data.distance_mm
                .map_or_else(|| "-".into(), |n| format!("{n}")),
            if data.position.is_some() {
                "present"
            } else {
                "off"
            },
            if p.haptics { "on" } else { "off" },
            if self.stats.devices.vibrator.is_some() { "present" } else { "absent" },
            if p.idle_dim { "on" } else { "off" }
        ))
    }

    fn light_glass(&mut self, sample: Option<Snapshot>) {
        let tilt = self.skin.style.tilt;
        self.ui.p.sky = None;
        if self.phone.is_none()
            || !self.ui.look.animations
            || tilt <= 0.
            || self.ui.app_icons.depth <= 0.002
            || self.ui.sensors.near
        {
            return;
        }
        let layout = &self.ui.displays.active;
        let degrees = layout.screen(layout.primary).map_or(0, |s| s.rotation);
        let target = Panel::light(sample, degrees) * tilt;
        let turn = self
            .ui
            .anim(id("phone-glass-light"), target, 0.215, Ease::Soft);
        if turn.abs() > 0.001 {
            let direction = Vec2::new(-0.62 + 0.785 * turn, -0.785 - 0.62 * turn);
            self.ui.p.sky = Some(direction.scale(1. / direction.length()));
        }
    }

    pub(super) fn sense(&mut self, live: Devices) {
        let pressed = self.ui.input.buttons.0 != 0;
        let release = self.ui.sensors.wait_release;
        let button = self
            .ui
            .sensors
            .update(live, self.phone.is_some(), pressed, self.ui.now);
        self.light_glass(live.sensors);
        let target = self.ui.sensors.gain;
        let smooth = self.ui.look.animations
            && self.ui.sensors.preferences.automatic
            && live.sensors.is_some_and(|sample| sample.lux.is_some());
        let duration = if smooth {
            if target < 70 { 0.42 } else { 0.24 }
        } else {
            0.
        };
        let level = self.ui.anim(
            id("sensor-ambient"),
            f32::from(target),
            duration,
            Ease::Soft,
        );
        self.ui.sensors.gain = (level.clamp(20., 100.) + 0.5) as u8;
        if release || self.ui.sensors.wait_release {
            // Drop rather than defer input, including any frames held at wake.
            self.ui.hold_input();
            self.cancel_phone_gesture();
        }
        if self.ui.sensors.candidate.is_some() {
            self.ui.anims.mark_active();
        }
        if self.sign_in_active() {
            self.ui.sensors.changed_volume = None;
            return;
        }
        match button {
            Some(Button::Lock) => {
                self.lock_session();
            }
            Some(key) => self.hardware_volume(key == Button::Louder),
            None => {}
        }
    }

    /// Adjust the same master channel from a side button or a USB HID
    /// Consumer Control key. The legacy PC speaker is an on/off device.
    pub fn hardware_volume(&mut self, louder: bool) {
        if self.sign_in_active() {
            return;
        }
        if self.phone.is_some() || self.settings.mixer.volume_supported() {
            let delta = if louder { 0.05 } else { -0.05 };
            self.settings.volume = (self.settings.volume + delta).clamp(0., 1.);
            self.settings.mixer.muted = false;
        } else {
            self.settings.set_output_enabled(louder);
        }
        self.ui.sensors.changed_volume = Some(self.ui.now);
        self.ui.anims.mark_active();
    }

    /// Toggle master mute without clearing application levels.
    pub fn hardware_mute(&mut self) {
        if self.sign_in_active() {
            return;
        }
        self.settings.set_output_enabled(!self.settings.output_enabled());
        self.ui.sensors.changed_volume = Some(self.ui.now);
        self.ui.anims.mark_active();
    }

    pub(super) fn follow_rotation(&mut self, protected: bool) {
        if self.phone.is_none()
            || self.ui.input.buttons.0 != 0
            || self.ui.sensors.wait_release
            || self.ui.displays.previewing()
        {
            return;
        }
        let sensed = self.ui.sensors.rotation();
        let degrees = if protected || !self.ui.sensors.preferences.rotate {
            0
        } else if let Some(i) = self.focused_index() {
            match &self.windows[i].app {
                App::Browser(_) | App::Video(_) | App::Photos(_) | App::Monitor(_) => sensed,
                App::Packages(app) => {
                    let layout = &self.ui.displays.active;
                    let current = layout.screen(layout.primary).map_or(0, |s| s.rotation);
                    app.android_rotation(sensed, current)
                }
                _ => 0,
            }
        } else {
            0
        };
        if self.ui.sensors.deferred != Some(degrees) {
            self.ui.sensors.deferred = None;
            self.request_phone_rotation(degrees);
        }
    }

    pub(super) fn rotation_failed(&mut self, rotation: u16) {
        self.ui.sensors.deferred = Some(rotation);
    }

    pub(super) fn sensor_overlay(&mut self, screen: Rect) -> bool {
        self.finish_haptics();
        if self.ui.sensors.near {
            self.ui.p.rect(screen, 0., Paint::Solid(Color::BLACK));
            return true;
        }
        let Some(time) = self.ui.sensors.changed_volume else {
            return false;
        };
        let age = (self.ui.now - time) as f32;
        if !(0.0..1.6).contains(&age) || self.sign_in_active() {
            self.ui.sensors.changed_volume = None;
            return false;
        }
        let opacity = if self.ui.look.animations {
            ((1.6 - age) / 0.32).clamp(0., 1.)
        } else {
            1.
        };
        let bounds = if self.phone.is_some() {
            screen
        } else {
            self.ui.primary_screen()
        };
        self.draw_key_volume(bounds, opacity);
        self.ui.anims.mark_active();
        false
    }

    fn draw_key_volume(&mut self, area: Rect, opacity: f32) {
        let Some(right) = self.skin.style.volume_edge else {
            return;
        };
        let on = self.settings.output_enabled();
        let level = if on { self.settings.volume } else { 0. };
        let ui = &mut self.ui;
        let level = ui.anim(id("volume-key-level"), level, 0.16, Ease::Out);
        let w = 30.;
        let h = self.skin.style.volume_height.min(area.h * 0.44);
        let gap = 12. - (1. - opacity) * (w + 18.);
        let x = if right {
            area.right() - gap - w
        } else {
            area.x + gap
        };
        let track = Rect::new(x, area.y + (area.h - h) * 0.36, w, h);
        let mark = Rect::new(x + 6., track.bottom() - 26., 18., 18.);
        let icon = if on { Icon::IVolume } else { Icon::IMute };
        ui.p.push_opacity(opacity);
        ui.lens(track, w * 0.5, Color::rgb_hex(0x14213c).with_alpha(0.78));
        ui.icon(icon, mark, Color::WHITE);
        if level > 0. {
            let bar = h * level.clamp(0., 1.);
            ui.p.push_clip(Rect::new(x, track.bottom() - bar, w, bar), 0.);
            ui.p.rect(track, w * 0.5, Paint::Solid(Color::WHITE));
            ui.icon(icon, mark, Color::rgb_hex(0x16223c));
            ui.p.pop_clip();
        }
        ui.p.pop_opacity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::DemoSystem;
    use orbita_mobile::{Call, Radio};
    use orbita_video::outputs::{Driver, Layout, Sink};

    fn phone() -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let sinks = alloc::vec![Sink::fixed("phone", Driver::Virtio, 480, 1040)];
        let layout = Layout::initial(&sinks).unwrap();
        d.attach_displays(sinks, layout);
        d
    }

    fn live(snapshot: Snapshot) -> Devices {
        Devices {
            sensors: Some(snapshot),
            ..Default::default()
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn preferences_are_checked_for_damage_and_survive_reopening_without_coordinates() {
        let mut d = phone();
        assert!(
            d.sensor_action("light auto")
                .unwrap()
                .contains("light=auto")
        );
        d.sensor_action("rotation lock").unwrap();
        d.sensor_action("proximity off").unwrap();
        let p = Preferences {
            automatic: true,
            rotate: false,
            proximity: false,
            haptics: true,
            idle_dim: false,
        };
        assert_eq!(Panel::load(d.sys.as_mut()).preferences, p);
        let mut bad = p.record();
        for i in 0..bad.len() {
            bad = p.record();
            bad[i] ^= 1;
            assert!(Preferences::read(&bad).is_none());
            assert!(Preferences::read(&bad[..i]).is_none());
        }
        assert!(d.sensor_action("light 102").is_err());
        d.sys.write_file(PREF, &bad).unwrap();
        assert!(d.sensor_action("rotation auto").is_err());
        assert_eq!(d.sys.read_limited(PREF, 12).unwrap(), bad);
        assert_eq!(d.ui.sensors.preferences, p);
    }

    #[test]
    #[cfg(feature = "system")]
    fn scripts_apply_sensor_preferences_and_open_the_same_monitor() {
        let mut d = phone();
        let result = d.sys.exec(
            "sensors light auto && ui sensors rotation lock && sensors proximity off && sensors show",
        );
        assert_eq!(result.status, 0, "{:?}", result.lines);
        d.poll_ui_actions();
        assert_eq!(
            d.ui.sensors.preferences,
            Preferences {
                automatic: true,
                rotate: false,
                proximity: false,
                haptics: true,
                idle_dim: false,
            }
        );
        assert!(matches!(
            d.windows.last().map(|w| &w.app),
            Some(App::Monitor(_))
        ));
        assert_eq!(
            d.ui.sensors.preferences,
            Panel::load(d.sys.as_mut()).preferences
        );
        assert!(d.sys.ui_action().is_none());
    }

    #[test]
    fn dimming_is_opt_in_and_removal_restores_the_user_ceiling() {
        let mut p = Panel::default();
        let night = live(Snapshot {
            lux: Some(0),
            ..Default::default()
        });
        p.update(night, true, false, 0.);
        assert_eq!(p.effective(70), 70);
        p.preferences.automatic = true;
        p.update(night, true, false, 0.1);
        assert_eq!(p.effective(70), 14);
        p.update(Devices::default(), true, false, 0.2);
        assert_eq!(p.effective(70), 70);
    }

    #[test]
    fn ambient_dimming_interrupts_and_never_rewrites_the_manual_ceiling() {
        let mut d = phone();
        d.ui.sensors.preferences.automatic = true;
        d.ui.look.animations = true;
        d.settings.brightness = 85;
        let day = live(Snapshot {
            lux: Some(9000),
            ..Default::default()
        });
        let night = live(Snapshot {
            lux: Some(0),
            ..Default::default()
        });
        d.sense(day);
        d.ui.now = 1.;
        d.sense(night);
        d.ui.now += 0.18;
        d.sense(night);
        let dimmed = d.ui.sensors.gain;
        assert!((21..100).contains(&dimmed));
        d.sense(day);
        assert_eq!(d.ui.sensors.gain, dimmed);
        d.ui.now += 0.28;
        d.sense(day);
        assert_eq!(d.ui.sensors.gain, 100);
        d.ui.look.animations = false;
        d.sense(night);
        assert_eq!(d.ui.sensors.effective(d.settings.brightness), 17);
        d.sense(Devices::default());
        assert_eq!(d.settings.brightness, 85);
        assert_eq!(d.ui.sensors.gain, 100);
    }

    #[test]
    fn only_an_active_phone_call_blanks_and_a_held_touch_must_lift() {
        let mut p = Panel::default();
        let mut d = live(Snapshot {
            distance_mm: Some(20),
            ..Default::default()
        });
        let call = Call {
            sequence: 1,
            began: 0,
            number: None,
            incoming: true,
            phase: Phase::Incoming,
            connected: None,
        };
        d.radio = Some(Radio {
            call: Some(call),
            ..Default::default()
        });
        p.update(d, true, false, 0.);
        assert!(!p.near);
        d.radio.as_mut().unwrap().call.as_mut().unwrap().phase = Phase::Active;
        p.update(d, false, false, 0.2);
        assert!(!p.near);
        p.update(d, true, false, 0.3);
        assert!(p.near && p.wait_release);
        d.sensors.as_mut().unwrap().distance_mm = Some(60);
        p.update(d, true, true, 0.4);
        assert!(p.near);
        d.sensors = None;
        p.update(d, true, true, 0.5);
        assert!(!p.near && p.wait_release);
        p.update(d, true, false, 0.6);
        assert!(!p.wait_release);
    }

    #[test]
    fn light_uses_the_active_axis_ignores_noise_and_settles_under_reduced_motion() {
        let gravity = |x, y, z| {
            Some(Snapshot {
                acceleration: Some([x, y, z]),
                ..Default::default()
            })
        };
        assert_eq!(Panel::light(gravity(6, 1002, 4), 0), 0.);
        assert_eq!(Panel::light(gravity(1900, 400, 600), 0), 0.);
        assert_eq!(Panel::light(gravity(1000, 0, 0), 90), 0.);
        let s = gravity(600, 800, 0);
        assert_eq!(Panel::light(s, 90), -Panel::light(s, 270));
        let mut d = phone();
        d.ui.app_icons.depth = 0.92;
        d.ui.look.animations = true;
        d.light_glass(None);
        d.light_glass(s);
        d.ui.now += 0.1;
        d.light_glass(s);
        let halfway = d.ui.p.sky.unwrap();
        d.ui.now += 0.2;
        d.light_glass(s);
        let settled = d.ui.p.sky.unwrap();
        assert!(settled.x > halfway.x && halfway.x > -0.62);
        assert!((settled.length() - 1.).abs() < 0.0001);
        let saved = d.ui.hold_input();
        assert!(d.ui.p.sky.is_none());
        d.ui.resume_input(saved);
        assert_eq!(d.ui.p.sky, Some(settled));
        d.ui.look.animations = false;
        d.light_glass(s);
        assert!(d.ui.p.sky.is_none());
    }

    #[test]
    fn usb_controls_use_real_master_settings_and_the_same_fading_overlay() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.hardware_volume(false);
        assert!(!d.settings.output_enabled());
        d.hardware_volume(true);
        assert!(d.settings.output_enabled());
        d.settings.mixer.pcm = true;
        d.settings.volume = 0.5;
        d.ui.now = 2.75;
        d.hardware_mute();
        assert!(d.settings.mixer.muted);
        assert_eq!(d.settings.volume, 0.5);
        assert_eq!(d.ui.sensors.changed_volume, Some(2.75));
        d.hardware_mute();
        assert_eq!(d.settings.volume, 0.5);
        d.hardware_volume(true);
        assert_eq!(d.settings.volume, 0.55);
        for _ in 0..30 {
            d.hardware_volume(false);
        }
        assert_eq!(d.settings.volume, 0.);
        assert!(!d.settings.output_enabled());
        for _ in 0..30 {
            d.hardware_volume(true);
        }
        assert_eq!(d.settings.volume, 1.);
        assert!(d.settings.output_enabled());
        d.ui.now = 4.5;
        assert!(!d.sensor_overlay(Rect::default()));
        assert!(d.ui.sensors.changed_volume.is_none());
    }

    #[test]
    fn physical_keys_are_consumed_once_without_opening_a_session() {
        let mut d = phone();
        let mut s = Snapshot {
            button: Some((6, Button::Louder)),
            ..Default::default()
        };
        d.settings.volume = 0.5;
        for _ in 0..6 {
            d.sense(live(s));
        }
        assert_eq!(d.settings.volume, 0.55);
        s.button = Some((7, Button::Quieter));
        d.sense(live(s));
        assert_eq!(d.settings.volume, 0.5);
        s.button = Some((8, Button::Lock));
        d.sense(live(s));
        assert!(!d.account_gate());
    }

    #[test]
    fn stable_tilt_rotates_an_app_but_never_creates_a_modeset_trial() {
        let mut d = phone();
        d.open(AppKind::Browser, None);
        let s = live(Snapshot {
            acceleration: Some([1000, 0, 0]),
            ..Default::default()
        });
        for (t, rotate) in [(0., false), (0.12, false), (0.22, true)] {
            d.ui.now = t;
            d.sense(s);
            d.follow_rotation(false);
            let mode = d.take_display_request();
            assert_eq!(mode.is_some(), rotate);
            if let Some(mode) = mode {
                assert_eq!(mode.size(), (1040, 480));
                d.display_applied(mode, t);
                assert!(!d.ui.displays.previewing());
            }
        }
        d.follow_rotation(true);
        let portrait = d.take_display_request().unwrap();
        assert_eq!(portrait.size(), (480, 1040));
        d.display_applied(portrait, 0.5);
        d.follow_rotation(false);
        assert!(d.take_display_request().is_some());
        d.display_failed();
        d.follow_rotation(false);
        assert!(d.take_display_request().is_none());
    }
}
