//! Validated desktop preferences independent from the language and layout records.
use super::{
    Settings,
    timezone::{NightHours, Region},
};
use crate::{
    anim::Ease,
    gfx::bitmap::crc32,
    tokens::{AccentChoice, Theme, ThemeMode, motion},
    ui::MotionPace,
};

/// Version 11 stores a global Android notification opt-out in bit 4 of byte 23.
/// Version 10 stores Fast or Calm in bits 6..7 of byte 67. Standard retains the older version.
/// Version 9 stores opt-outs for three application notice channels in bits 3..5 of byte 67.
/// Version 8 uses bits 1 and 2 of byte 67 to block camera or microphone
/// requests. Permission grants are scoped to a session and are never saved.
/// The v7 extension uses bit 0 of byte 67 for hidden home labels. Continue
/// writing v6 while labels are visible. The v6 fields are hue and saturation,
/// v5 adds lens strength, icon tone and size. Version 4
/// stored brightness at byte 60 and required reserved bytes to be zero.
pub const SIZE: usize = 72;

/// Save compact preferences. The existing theme, layout and preset keep their records.
pub fn encode(settings: &Settings) -> [u8; SIZE] {
    let s = settings;
    let mut bytes = [0; SIZE];
    bytes[..5].copy_from_slice(b"OBDP\x06");
    if s.look.hide_phone_labels {
        bytes[4] = 7;
        bytes[67] = 1;
    }
    if s.media_policy.flags() != 0 {
        bytes[4] = 8;
        bytes[67] |= s.media_policy.flags() << 1;
    }
    if s.blocked_notices & 7 != 0 {
        bytes[4] = 9;
        bytes[67] |= (s.blocked_notices & 7) << 3;
    }
    if s.look.motion_pace != MotionPace::Standard {
        bytes[4] = 10;
        bytes[67] |= (s.look.motion_pace as u8) << 6;
    }
    if let AccentChoice::Spectrum { hue, saturation } = s.accent {
        bytes[5] = AccentChoice::ALL.len() as u8;
        bytes[64..66].copy_from_slice(&hue.to_le_bytes());
        bytes[66] = saturation;
    } else {
        bytes[5] = s.accent.index() as u8;
    }
    bytes[6] = libm::roundf(s.cursor_size) as u8;
    bytes[7] = libm::roundf(s.look.blur * 100.) as u8;
    bytes[8] = s.animation_hz;
    bytes[9] = s.warmth;
    bytes[10] = s.dock_size;
    bytes[11] = libm::roundf(s.volume * 100.) as u8;
    bytes[12..14].copy_from_slice(&s.utc_offset.to_le_bytes());
    for (bit, value) in [
        s.look.animations,
        s.look.noise,
        s.look.accent_cursor,
        s.show_fps,
        s.dnd,
        s.sounds,
        s.bottom,
        s.list_launcher,
        s.magnify,
        s.auto_hide,
        s.custom_wallpaper,
    ]
    .into_iter()
    .enumerate()
    {
        bytes[14 + bit / 8] |= u8::from(value) << (bit % 8);
    }
    bytes[15] |= (s.quiet_apps & 31) << 3;
    bytes[16] = s.look.icon_style;
    bytes[17..23].copy_from_slice(&s.mixer.levels);
    let scale = [0, 100, 125, 150, 175, 200]
        .iter()
        .position(|v| *v == s.ui_percent)
        .unwrap_or(0);
    bytes[23] = u8::from(s.mixer.muted) | ((scale as u8) << 1);
    if !s.android_notifications_allowed() {
        bytes[4] = 11;
        bytes[23] |= 0x10;
    }
    if let Some(zone) = s.region {
        let name = zone.name().as_bytes();
        bytes[24..24 + name.len()].copy_from_slice(name);
    }
    if let Some(hours) = s.night_hours {
        bytes[56..58].copy_from_slice(&hours.start().to_le_bytes());
        bytes[58..60].copy_from_slice(&hours.end().to_le_bytes());
    }
    bytes[60] = s.brightness;
    bytes[61] = s.look.glass;
    bytes[62] = s.look.icon_tone;
    bytes[63] = s.look.icon_size;
    let checksum = crc32(&bytes[..SIZE - 4]);
    bytes[SIZE - 4..].copy_from_slice(&checksum.to_le_bytes());
    bytes
}

/// Apply a complete valid record or leave the previous settings intact.
pub fn restore(s: &mut Settings, b: &[u8]) -> bool {
    let apk_blocked = b.len() == SIZE && b[4] == 11 && b[23] & 0x10 != 0;
    let mut scale = b.get(23).copied().unwrap_or_default() >> 1;
    if apk_blocked { scale &= !8; }
    let motion_pace = if b.len() == SIZE {
        match (b[4], b[67]) {
            (6, 0) | (7, 0..=1) | (8, 2..=7) | (9, 8..=63) => MotionPace::Standard,
            (11, 0..=63) if apk_blocked => MotionPace::Standard,
            (10, flags) | (11, flags) if b[4] == 10 || apk_blocked => {
                let Some(pace) = super::preferences::motion_override(flags >> 6) else {
                    return false;
                };
                pace
            }
            _ => return false,
        }
    } else {
        MotionPace::Standard
    };
    let (levels, muted) = match b.len() {
        24 if b.starts_with(b"OBDP\x01") && b[17..20] == [0; 3] => ([100; 6], false),
        28 | 64 | 68 | SIZE
            if ((b.len() == 28 && b.starts_with(b"OBDP\x02"))
                || (b.len() == 64 && b.starts_with(b"OBDP\x03"))
                || (((b.len() == 68 && matches!(b[4],4 | 5))
                    || (b.len() == SIZE && b.starts_with(b"OBDP")))
                    && b[60] <= 100
                    && ((b.starts_with(b"OBDP\x04") && b[61..64] == [0; 3])
                        || ((b.starts_with(b"OBDP\x05") || b[4] >= 6) && b[61] <= 100 && b[62] <= 2
                            && (75..=115).contains(&b[63])))))
                && scale <= 5
                && b[17..23].iter().all(|v| v & 127 <= 100) =>
        {
            let mut levels = [0; 6];
            levels.copy_from_slice(&b[17..23]);
            (levels, b[23] & 1 != 0)
        }
        _ => return false,
    };
    let end = b.len() - 4;
    if crc32(&b[..end]).to_le_bytes() != b[end..]
        || (b.len() == 24 && b[15] > 7)
        || b[16] > if b[4] >= 5 { 5 } else { 4 }
        || b[5] as usize >= AccentChoice::ALL.len() + usize::from(b[4] >= 6)
        || !(16..=64).contains(&b[6])
        || b[7] > 150
        || !matches!(b[8], 30 | 60 | 90 | 120)
        || b[9] > 100
        || !(32..=64).contains(&b[10])
        || b[11] > 100
    {
        return false;
    }
    let offset = i16::from_le_bytes([b[12], b[13]]);
    if !(-720..=840).contains(&offset) {
        return false;
    }
    let mut region = None;
    let mut hours = None;
    if b.len() >= 64 {
        let Ok(name) = core::str::from_utf8(&b[24..56]) else {
            return false;
        };
        let name = name.trim_end_matches('\0');
        if !name.is_empty() {
            let Some(zone) = Region::find(name) else {
                return false;
            };
            region = Some(zone);
        }
        if b[56..60] != [0; 4] {
            hours = NightHours::new(
                u16::from_le_bytes([b[56], b[57]]),
                u16::from_le_bytes([b[58], b[59]]),
            );
            if hours.is_none() {
                return false;
            }
        }
    }
    let accent = if b[4] >= 6 && b[5] as usize == AccentChoice::ALL.len() {
        let hue = u16::from_le_bytes([b[64], b[65]]);
        let saturation = b[66];
        if hue > 360 || saturation > 100 { return false; }
        AccentChoice::Spectrum { hue, saturation }
    } else {
        if b[4] >= 6 && b[64..67] != [0; 3] { return false; }
        AccentChoice::from_index(b[5] as usize)
    };
    s.brightness = if b.len() >= 68 { b[60] } else { 100 };
    s.look.glass = if b[4] >= 5 { b[61] } else { 100 };
    s.look.icon_tone = if b[4] >= 5 { b[62] } else { 0 };
    s.look.hide_phone_labels = b[4] >= 7 && b[67] & 1 != 0;
    s.media_policy.restore(if b[4] >= 8 { (b[67] >> 1) & 3 } else { 0 });
    s.blocked_notices = if b[4] >= 9 { (b[67] >> 3) & 7 } else { 0 };
    if apk_blocked { s.blocked_notices |= super::APK_NOTICES; }
    s.look.motion_pace = motion_pace;
    s.look.icon_size = if b[4] >= 5 { b[63] } else { 100 };
    s.region = region;
    s.night_hours = hours;
    s.accent = accent;
    s.look.icon_style = b[16];
    s.quiet_apps = b[15] >> 3;
    s.cursor_size = b[6].into();
    s.look.blur = b[7] as f32 / 100.;
    s.animation_hz = b[8];
    s.warmth = b[9];
    s.dock_size = b[10];
    s.volume = b[11] as f32 / 100.;
    s.mixer.levels = levels;
    s.mixer.muted = muted;
    s.ui_percent = if b.len() >= 28 {
        [0, 100, 125, 150, 175, 200][usize::from(scale)]
    } else {
        0
    };
    s.utc_offset = offset;
    let flag = |bit: usize| b[14 + bit / 8] & (1 << (bit % 8)) != 0;
    s.look.animations = flag(0);
    s.look.noise = flag(1);
    s.look.accent_cursor = flag(2);
    s.show_fps = flag(3);
    s.dnd = flag(4);
    s.sounds = flag(5);
    s.bottom = flag(6);
    s.list_launcher = flag(7);
    s.magnify = flag(8);
    s.auto_hide = flag(9);
    s.custom_wallpaper = flag(10);
    true
}

#[derive(Default)]
pub(super) struct Palette {
    endpoints: Option<(Theme, Theme)>,
    cached: Option<(ThemeMode, AccentChoice, Theme)>,
    start: f64,
    duration: f32,
}

impl Palette {
    /// Reuse the derived colors, especially for custom hues where finding
    /// a readable foreground requires several linear-light conversions.
    pub(super) fn target(&mut self, mode: ThemeMode, choice: AccentChoice) -> Theme {
        if let Some((m, a, theme)) = self.cached && mode == m && choice == a {
            return theme;
        }
        let theme = Theme::for_mode(mode).with_accent(choice);
        self.cached = Some((mode, choice, theme));
        theme
    }

    pub(super) fn sample(&mut self, target: Theme, now: f64, factor: f32) -> Theme {
        let (from, to) = *self.endpoints.get_or_insert((target, target));
        if factor <= 0. {
            self.duration = 0.;
            self.endpoints = Some((target, target));
            return target;
        }
        let k = if self.duration > 0. {
            ((now - self.start) as f32 / self.duration).clamp(0., 1.)
        } else { 1. };
        let current = if k >= 1. || from == to {
            to
        } else {
            from.blend(to, Ease::Soft.apply(k))
        };
        if to != target {
            self.endpoints = Some((current, target));
            self.start = now;
            self.duration = motion::BASE * factor;
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    #[cfg(feature="system")]
    use crate::shell::Desktop;
    use crate::tokens::{DARK, LIGHT};

    #[test]
    fn motion_preserves_all_phone_label_device_and_notice_flags() {
        for flags in 0..=63 {
            let mut src = Settings::default();
            src.look.animations = false;
            src.look.hide_phone_labels = flags & 1 != 0;
            src.allow_camera_requests(flags & 2 == 0);
            src.allow_microphone_requests(flags & 4 == 0);
            src.blocked_notices = flags >> 3;
            let old = encode(&src);
            let version = match flags {
                0 => 6,
                1 => 7,
                2..=7 => 8,
                _ => 9,
            };
            assert_eq!((old[4], old[67]), (version, flags));
            let mut loaded = Settings::default();
            for (pace, bits) in [(MotionPace::Fast, 0x40), (MotionPace::Calm, 0x80)] {
                src.look.motion_pace = pace;
                let b = encode(&src);
                assert_eq!((b[4], b[67]), (10, flags | bits));
                assert_eq!(b[5..67], old[5..67]);
                assert!(restore(&mut loaded, &b));
                assert_eq!(loaded, src);
            }
            assert!(restore(&mut loaded, &old));
            assert_eq!(loaded.look.motion_pace, MotionPace::Standard);
            assert_eq!(encode(&loaded), old);
        }
    }

    #[test]
    fn android_notices_opt_out_preserves_scale_mute_motion_and_other_channels() {
        for flags in 0..16 {
            for scale in [0, 100, 125, 150, 175, 200] {
                for pace in [MotionPace::Standard, MotionPace::Fast, MotionPace::Calm] {
                    let mut original = Settings::default();
                    original.blocked_notices = flags;
                    original.mixer.muted = flags & 1 == 1;
                    original.ui_percent = scale;
                    original.look.motion_pace = pace;
                    let bytes = encode(&original);
                    assert_eq!(bytes[4] == 11, !original.android_notifications_allowed());
                    let mut loaded = Settings::default();
                    assert!(restore(&mut loaded, &bytes));
                    assert_eq!(original, loaded);
                    assert_eq!(encode(&loaded), bytes);
                }
            }
        }
        for (version, volume, options) in [
            (6, 16, 0), (10, 16, 64), (11, 0, 0), (11, 28, 0),
            (11, 48, 0), (11, 16, 192),
        ] {
            let mut loaded = Settings::default();
            let mut bytes = encode(&loaded);
            bytes[4] = version;
            bytes[23] = volume;
            bytes[67] = options;
            let checksum = crc32(&bytes[..SIZE - 4]);
            bytes[SIZE - 4..].copy_from_slice(&checksum.to_le_bytes());
            assert!(!restore(&mut loaded, &bytes));
            assert_eq!(loaded, Settings::default());
        }
    }

    #[test]
    fn invalid_motion_codes_are_atomic_even_with_a_valid_checksum() {
        let mut before = Settings::default();
        before.look.motion_pace = MotionPace::Calm;
        before.allow_microphone_requests(false);
        before.blocked_notices = 5;
        let mut loaded = before;
        for (version, flags) in [
            (6, 64), (7, 65), (8, 130), (9, 72), (10, 0), (10, 63),
            (10, 192), (10, 255), (11, 64),
        ] {
            let mut b = encode(&Settings::default());
            b[4] = version;
            b[67] = flags;
            let checksum = crc32(&b[..SIZE - 4]);
            b[SIZE - 4..].copy_from_slice(&checksum.to_le_bytes());
            assert!(!restore(&mut loaded, &b));
            assert_eq!(loaded, before);
        }
    }

    #[test]
    fn custom_accent_validates_the_record_and_survives_script_errors() {
        let mut src = Settings::default();
        crate::shell::Desktop::shell_command(&mut src, "accent hue 343 73");
        let expected = AccentChoice::Spectrum { hue: 343, saturation: 73 };
        assert_eq!(src.accent, expected);
        let mut loaded = Settings::default();
        assert!(restore(&mut loaded, &encode(&src)));
        for bad in ["hue -1 0", "hue 361 3", "hue 23 101", "hue 31", "hue 12 34 extra", "20"] {
            crate::shell::Desktop::shell_command(&mut loaded, &format!("accent {bad}"));
            assert_eq!(loaded.accent, expected);
        }
        for (offset, bad) in [(65, 3), (66, 101), (67, 255), (5, 1)] {
            let mut raw = encode(&src);
            raw[offset] = bad;
            let checksum = crc32(&raw[..SIZE-4]);
            raw[SIZE-4..].copy_from_slice(&checksum.to_le_bytes());
            assert!(!restore(&mut loaded, &raw));
            assert_eq!(loaded, src);
        }
    }

    #[test]
    fn glass_slider_round_trip_legacy_default_and_invalid_records() {
        let mut saved = Settings::default();
        saved.brightness = 37;
        let mut out = Settings::default();
        for arg in ["0", "100", "62"] {
            crate::shell::Desktop::shell_command(&mut saved, &format!("glass {arg}"));
            assert!(restore(&mut out, &encode(&saved)));
            assert_eq!(out.look.glass, arg.parse::<u8>().unwrap());
        }
        for arg in ["-1", "101", "5.5", "ab", ""] {
            crate::shell::Desktop::shell_command(&mut saved, &format!("glass {arg}"));
            assert_eq!(saved.look.glass, 62);
        }
        saved.look.glass = 115;
        assert!(!restore(&mut out, &encode(&saved)));
        assert_eq!(out.look.glass, 62);
        let mut legacy: [u8; 68] = encode(&saved)[..68].try_into().unwrap();
        legacy[4] = 4;
        legacy[61..64].fill(0);
        let checksum = crc32(&legacy[..64]);
        legacy[64..].copy_from_slice(&checksum.to_le_bytes());
        out.look.motion_pace = MotionPace::Fast;
        assert!(restore(&mut out, &legacy));
        assert_eq!(out.look.motion_pace, MotionPace::Standard);
        assert_eq!(out.brightness, 37);
        assert_eq!(out.look.glass, 100);
    }

    #[test]
    fn brightness_uses_validated_v4_and_v3_keeps_its_region() {
        let mut saved = Settings::default();
        saved.region = Region::find("Europe/Riga");
        for arg in ["0","42","100","19"] {
            crate::shell::Desktop::shell_command(&mut saved, &format!("brightness {arg}"));
            assert_eq!(saved.brightness, arg.parse::<u8>().unwrap());
        }
        for invalid in ["101","-1","87 1","other"] {
            crate::shell::Desktop::shell_command(&mut saved, &format!("brightness {invalid}"));
            assert_eq!(saved.brightness, 19);
        }
        let mut out = Settings::default();
        assert!(restore(&mut out, &encode(&saved)));
        assert_eq!(out.brightness, 19);
        let mut v3 = [0; 64];
        v3[..60].copy_from_slice(&encode(&saved)[..60]);
        v3[4] = 3;
        let checksum = crc32(&v3[..60]);
        v3[60..].copy_from_slice(&checksum.to_le_bytes());
        assert!(restore(&mut out, &v3));
        assert_eq!(out.brightness,100);
        assert_eq!(out.region, saved.region);
        saved.brightness=101;
        assert!(!restore(&mut out, &encode(&saved)));
        assert_eq!(out.brightness,100);
    }

    #[test]
    fn phone_labels_survive_a_restart_without_rewriting_older_profiles() {
        let mut s = Settings::default();
        let v6 = encode(&s);
        assert_eq!(v6[4], 6);
        for accent in [s.accent, AccentChoice::Spectrum {hue: 311, saturation: 71}] {
            s.accent = accent;
            crate::shell::Desktop::shell_command(&mut s, "icons labels off").unwrap();
            let b = encode(&s);
            assert_eq!((b[4], b[67]), (7, 1));
            let mut profile = Settings::default();
            assert!(restore(&mut profile, &b));
            assert!(profile.look.hide_phone_labels);
            assert_eq!(profile.accent, accent);
            for cmd in ["icons labels", "icons labels on x", "icons labels xx"] {
                crate::shell::Desktop::shell_command(&mut profile, cmd).unwrap();
                assert_eq!(encode(&profile), b);
            }
            for (version, flags) in [(6, 1), (7, 2), (7, 255), (8, 0)] {
                let mut bad = b;
                bad[4] = version;
                bad[67] = flags;
                let checksum = crc32(&bad[..68]);
                bad[68..].copy_from_slice(&checksum.to_le_bytes());
                assert!(!restore(&mut profile, &bad));
                assert_eq!(encode(&profile), b);
            }
            assert!(restore(&mut profile, &v6));
            assert!(!profile.look.hide_phone_labels);
            crate::shell::Desktop::shell_command(&mut s, "icons labels on").unwrap();
            assert_eq!(encode(&s)[4], 6);
        }
    }

    #[test]
    fn scripted_artwork_size_and_tone_are_atomic_and_persistent() {
        let mut saved = Settings::default();
        for cmd in ["icons clear dark", "icons size 83"] {
            crate::shell::Desktop::shell_command(&mut saved, cmd).unwrap();
        }
        let mut restored = Settings::default();
        assert!(restore(&mut restored, &encode(&saved)));
        assert_eq!(restored.look.icon_size, 83);
        assert_eq!(restored.look.icon_tone, 2);
        assert_eq!(restored.look.icon_style, 5);
        for cmd in ["icons light test", "icons size 74", "icons size 116", "icons size 97 px", "icons accent bad", "icons accent light dark"] {
            crate::shell::Desktop::shell_command(&mut restored, cmd).unwrap();
            assert_eq!(restored.look, saved.look);
        }
        saved.look.icon_tone = 3;
        assert!(!restore(&mut restored, &encode(&saved)));
        saved.look.icon_tone = 0;
        saved.look.icon_size = 0;
        assert!(!restore(&mut restored, &encode(&saved)));
    }

    #[test]
    fn icon_mode_round_trip_and_unknown_values() {
        let mut saved = Settings::default();
        let mut out = Settings::default();
        for style in 0..=5 {
            saved.look.icon_style = style;
            assert!(restore(&mut out, &encode(&saved)));
            assert_eq!(out.look.icon_style, style);
        }
        saved.look.icon_style = 6;
        assert!(!restore(&mut out, &encode(&saved)));
        assert_eq!(out.look.icon_style, 5);
    }

    #[test]
    fn validated_preferences_are_atomic_and_leave_theme_alone() {
        let mut old = Settings::default();
        old.warmth = 60;
        old.ui_percent = 125;
        old.quiet_apps = 0b10001;
        old.utc_offset = 345;
        old.region = Region::find("America/Argentina/Buenos_Aires");
        old.night_hours = NightHours::new(1200, 455);
        old.dnd = true;
        old.magnify = false;
        old.animation_hz = 120;
        old.dock_size = 62;
        old.accent = AccentChoice::Rose;
        let record = encode(&old);
        let mut restored = Settings::default();
        assert!(restore(&mut restored, &record));
        assert_eq!(old, restored);
        for index in 0..SIZE {
            let mut corrupt = record;
            corrupt[index] ^= 1;
            assert!(!restore(&mut restored, &corrupt));
            assert!(!restore(&mut restored, &record[..index]));
            assert_eq!(old, restored);
        }
        old.animation_hz = 0;
        assert!(!restore(&mut restored, &encode(&old)));
    }

    #[test]
    fn cached_accent_follows_both_inputs() {
        let mut palette = Palette::default();
        for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::Dark] {
            for color in [AccentChoice::Blue, AccentChoice::Spectrum { hue: 112, saturation: 76 }] {
                let expected = Theme::for_mode(mode).with_accent(color);
                assert_eq!(palette.target(mode, color), expected);
                assert_eq!(palette.target(mode, color), expected);
            }
        }
    }

    #[test]
    fn motion_palette_keeps_its_duration_until_the_next_transition() {
        for pace in [MotionPace::Fast, MotionPace::Standard, MotionPace::Calm] {
            let mut palette = Palette::default();
            let duration = f64::from(motion::BASE * pace.factor());
            assert_eq!(palette.sample(DARK, 0., 1.), DARK);
            assert_eq!(palette.sample(LIGHT, 1., pace.factor()), DARK);
            let mid = palette.sample(LIGHT, 1. + duration / 2., 1.);
            assert_eq!(mid, DARK.blend(LIGHT, Ease::Soft.apply(0.5)));
            assert_eq!(palette.sample(LIGHT, 1. + duration, 1.), LIGHT);
            assert_eq!(palette.sample(DARK, 2., 0.), DARK);
            assert_eq!(palette.sample(DARK, 2.01, pace.factor()), DARK);
        }
    }

    #[test]
    fn palette_retarget_starts_at_current_color_and_reduced_motion_finishes_now() {
        let mut palette = Palette::default();
        assert_eq!(palette.sample(DARK, 1., 1.), DARK);
        assert_eq!(palette.sample(LIGHT, 2., 1.), DARK);
        let half = palette.sample(LIGHT, 2.12, 1.);
        assert_ne!(half, LIGHT);
        assert_ne!(half, DARK);
        let other = DARK.with_accent(AccentChoice::Rose);
        assert_eq!(palette.sample(other, 2.12, 1.), half);
        assert_eq!(palette.sample(other, 2.13, 0.), other);
        assert_eq!(palette.sample(other, 3., 1.), other);
    }

    #[test]
    #[cfg(feature = "system")]
    fn invalid_or_missing_photo_keeps_the_last_good_background() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let png = include_bytes!("../../../../assets/wallpapers/previews/alpine.png");
        d.sys.write_file("/home/user/pic.png", png).unwrap();
        d.choose_background("/home/user/pic.png").unwrap();
        let key = d.custom.as_ref().unwrap().key;
        d.sys.write_file("/home/user/pic.png", b"bad").unwrap();
        assert!(d.choose_background("/home/user/pic.png").is_err());
        assert!(d.choose_background("/home/user/../etc/file").is_err());
        assert_eq!(d.custom.as_ref().unwrap().key, key);
        d.restore_background();
        assert!(!d.settings.custom_wallpaper);
    }
}
