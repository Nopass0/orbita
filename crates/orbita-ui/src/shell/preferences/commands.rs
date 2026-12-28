//! Script-friendly preferences. Each operation consumes one already expanded
//! shell argument. Values cannot be interpreted as another shell command.
use super::super::{AccentChoice, IconStyle, Language, Settings, ThemeMode, Wallpaper};
use crate::ui::MotionPace;
use alloc::{format, string::String};

fn choice(
    setting: &mut bool,
    value: Option<&str>,
    yes: &str,
    no: &str,
) -> Result<String, &'static str> {
    if let Some(value) = value {
        *setting = if value == yes {
            true
        } else if value == no {
            false
        } else {
            return Err("unsupported preference value");
        };
    }
    Ok(String::from(if *setting { yes } else { no }))
}

impl Settings {
    /// Read one preference or set it to a validated literal and return the
    /// effective value. Reads and invalid assignments never modify settings.
    /// Input comes from a shell attached to the current desktop session.
    pub fn preference(&mut self, name: &str, value: Option<&str>) -> Result<String, &'static str> {
        let switch = |flag: &mut bool| choice(flag, value, "on", "off");
        match name {
            "theme" => {
                if let Some(v) = value {
                    self.mode = match v {
                        "light" => ThemeMode::Light,
                        "dark" => ThemeMode::Dark,
                        _ => return Err("theme light|dark"),
                    };
                }
                Ok(String::from(if self.mode == ThemeMode::Light {
                    "light"
                } else {
                    "dark"
                }))
            }
            "lang" => {
                if let Some(v) = value {
                    self.language = Language::from_key(v).ok_or("lang ru|en")?;
                }
                Ok(self.language.key().into())
            }
            "icons" => {
                if let Some(v) = value {
                    self.icon_style = IconStyle::parse(v).ok_or("icons color|tinted|mono")?;
                }
                Ok(self.icon_style.key().into())
            }
            "volume" => {
                if let Some(v) = value {
                    let level = v
                        .parse::<u8>()
                        .ok()
                        .filter(|v| *v <= 100)
                        .ok_or("volume 0..100")?;
                    self.volume = f32::from(level) / 100.;
                }
                Ok(format!("{:.0}", self.volume * 100.))
            }
            "cursor" => {
                if let Some(v) = value {
                    self.cursor_size = f32::from(
                        v.parse::<u8>()
                            .ok()
                            .filter(|n| (16..=64).contains(n))
                            .ok_or("cursor 16..64")?,
                    );
                }
                Ok(format!("{:.0}", self.cursor_size))
            }
            "timezone" => {
                if let Some(v) = value {
                    self.utc_offset = v
                        .parse::<i16>()
                        .ok()
                        .filter(|n| (-720..=840).contains(n) && n % 15 == 0)
                        .ok_or("timezone -720..840 in 15-minute steps")?;
                }
                Ok(format!("{}", self.utc_offset))
            }
            "wallpaper" => {
                if let Some(v) = value {
                    self.wallpaper = Wallpaper::from_key(v).ok_or("unknown wallpaper")?;
                }
                Ok(self.wallpaper.key().into())
            }
            "accent" => {
                if let Some(v) = value {
                    let idx = v
                        .parse::<usize>()
                        .ok()
                        .filter(|i| *i < AccentChoice::ALL.len())
                        .ok_or("unknown accent index")?;
                    self.accent = AccentChoice::from_index(idx);
                }
                Ok(format!("{}", self.accent.index()))
            }
            "blur" => {
                if let Some(v) = value {
                    self.look.blur = v
                        .parse::<f32>()
                        .ok()
                        .filter(|n| (0.0..=1.5).contains(n))
                        .ok_or("blur 0..1.5")?;
                }
                Ok(format!("{}", self.look.blur))
            }
            "panel" => choice(&mut self.bottom, value, "bottom", "top"),
            "launcher" => choice(&mut self.list_launcher, value, "list", "grid"),
            "camera-requests" | "microphone-requests" => {
                let camera = name == "camera-requests";
                let mut allow = if camera { self.camera_allowed() } else { self.microphone_allowed() };
                let result = switch(&mut allow)?;
                if camera {
                    self.allow_camera_requests(allow);
                } else {
                    self.allow_microphone_requests(allow);
                }
                Ok(result)
            }
            "previews" => choice(&mut self.redact, value, "hide", "show"),
            "cursor-color" => choice(&mut self.look.accent_cursor, value, "accent", "white"),
            "sound" => switch(&mut self.sounds),
            "dnd" => switch(&mut self.dnd),
            "fps" => switch(&mut self.show_fps),
            "vsync" => switch(&mut self.vsync),
            "anim" => switch(&mut self.look.animations),
            "motion" => {
                if let Some(v) = value {
                    self.look.motion_pace = match v {
                        "standard" => MotionPace::Standard,
                        "fast" => MotionPace::Fast,
                        "calm" => MotionPace::Calm,
                        _ => return Err("motion standard|fast|calm"),
                    };
                }
                Ok(String::from(match self.look.motion_pace {
                    MotionPace::Standard => "standard",
                    MotionPace::Fast => "fast",
                    MotionPace::Calm => "calm",
                }))
            }
            "noise" => switch(&mut self.look.noise),
            _ => Err("unknown preference"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_can_choose_a_pace_while_animations_are_off() {
        let mut s = Settings::default();
        assert_eq!(s.preference("motion", None).unwrap(), "standard");
        for (name, factor) in [("fast", 0.70), ("calm", 1.40), ("standard", 1.0)] {
            s.preference("anim", Some("off")).unwrap();
            assert_eq!(s.preference("motion", Some(name)).unwrap(), name);
            assert_eq!(s.look.motion_factor(), 0.);
            let saved = s;
            for invalid in ["", "off", "Fast", "fast extra", "calm; echo bad"] {
                assert!(s.preference("motion", Some(invalid)).is_err());
                assert_eq!(s, saved);
            }
            s = Settings::from_portable(&s.portable_bytes()).unwrap();
            assert_eq!(s.preference("anim", None).unwrap(), "off");
            assert_eq!(s.preference("motion", None).unwrap(), name);
            assert_eq!(s, saved);
            s.preference("anim", Some("on")).unwrap();
            assert_eq!(s.look.motion_factor(), factor);
        }
    }

    #[test]
    fn script_reads_do_not_toggle_and_writes_survive_the_portable_format() {
        let mut settings = Settings::default();
        for (name, value) in [
            ("theme", "light"),
            ("icons", "mono"),
            ("lang", "en"),
            ("volume", "18"),
            ("camera-requests", "off"),
            ("microphone-requests", "off"),
            ("cursor", "32"),
            ("timezone", "-210"),
            ("wallpaper", "lagoon"),
            ("accent", "1"),
            ("blur", "0.5"),
            ("panel", "bottom"),
            ("launcher", "list"),
            ("previews", "hide"),
            ("cursor-color", "accent"),
            ("sound", "off"),
            ("dnd", "on"),
            ("fps", "on"),
            ("vsync", "on"),
            ("anim", "off"),
            ("noise", "off"),
        ] {
            assert_eq!(settings.preference(name, Some(value)).unwrap(), value);
            let saved = settings.portable_bytes();
            assert_eq!(settings.preference(name, None).unwrap(), value);
            assert_eq!(saved, settings.portable_bytes());
            let mut restored = Settings::from_portable(&saved).unwrap();
            assert_eq!(restored.preference(name, None).unwrap(), value);
        }
    }

    #[test]
    fn shell_assignments_are_literal_and_reject_bad_inputs_atomically() {
        let mut settings = Settings::default();
        let before = settings.portable_bytes();
        for (name, value) in [
            ("theme", "light; shutdown"),
            ("icons", "missing"),
            ("volume", "256"),
            ("camera-requests", "grant"),
            ("microphone-requests", "2"),
            ("timezone", "721"),
            ("cursor", "15"),
            ("cursor", "NaN"),
            ("blur", "NaN"),
            ("accent", "999"),
            ("dnd", "true"),
            ("other", "x"),
        ] {
            assert!(settings.preference(name, Some(value)).is_err());
            assert_eq!(settings.portable_bytes(), before);
        }
    }
}
