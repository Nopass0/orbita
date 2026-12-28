//! Versioned Live preferences. Decoding rejects unexpected values atomically.
mod commands;
use super::{AccentChoice, Settings, wallpaper};
use crate::input::layout_shortcut::LayoutPreference;
use crate::ui::MotionPace;
use orbita_abi::appearance::Snapshot;

/// UI03 and desktop v10 require a non-default pace. Standard uses the older formats.
pub(super) fn motion_override(code: u8) -> Option<MotionPace> {
    match code {
        1 => Some(MotionPace::Fast),
        2 => Some(MotionPace::Calm),
        _ => None,
    }
}

impl Settings {
    /// Stable, padding-independent preferences for portable storage.
    pub fn portable_bytes(&self) -> [u8; 80] {
        let mut b = [0; 80];
        b[4..12].copy_from_slice(
            &Snapshot {
                appearance: self.appearance(),
                revision: 0,
            }
            .encode()
            .to_le_bytes(),
        );
        b[12..19].copy_from_slice(
            &LayoutPreference {
                layout: self.keyboard_layout,
                shortcut: self.layout_shortcut,
            }
            .encode(),
        );
        b[19] = self.accent.index() as u8;
        b[20..52].copy_from_slice(&wallpaper::preference::encode(self.wallpaper));
        b[52..56].copy_from_slice(&self.volume.to_le_bytes());
        b[56..60].copy_from_slice(&self.cursor_size.to_le_bytes());
        b[60..64].copy_from_slice(&self.look.blur.to_le_bytes());
        b[64..66].copy_from_slice(&self.utc_offset.to_le_bytes());
        for (slot, value) in b[66..].iter_mut().zip([
            self.look.noise,
            self.look.animations,
            self.look.accent_cursor,
            self.show_fps,
            self.vsync,
            self.dnd,
            self.bottom,
            self.list_launcher,
            self.sounds,
            self.wifi,
        ]) {
            *slot = u8::from(value);
        }
        b[76] = self.icon_style as u8;
        b[77] = u8::from(self.redact);
        b[78] = self.media_policy.flags();
        b[79] = self.look.motion_pace as u8;
        let version = match (self.look.motion_pace, b[78]) {
            (MotionPace::Standard, 0) => b"UI01",
            (MotionPace::Standard, _) => b"UI02",
            _ => b"UI03",
        };
        b[..4].copy_from_slice(version);
        b
    }
    /// Restore preferences from a checked UI01, UI02 or UI03 record. Grants stay ephemeral.
    pub fn from_portable(b: &[u8]) -> Option<Self> {
        if b.len() != 80 || b[66..76].iter().any(|v| *v > 1) || b[77] > 1 {
            return None;
        }
        let motion_pace = match (&b[..4], b[78], b[79]) {
            (b"UI01", 0, 0) | (b"UI02", 1..=3, 0) => MotionPace::Standard,
            (b"UI03", 0..=3, code) => motion_override(code)?,
            _ => return None,
        };
        let a = Snapshot::decode(u64::from_le_bytes(b[4..12].try_into().ok()?))?;
        if a.revision != 0 {
            return None;
        }
        let keys = LayoutPreference::decode(&b[12..19])?;
        let mut s = Self::default();
        s.set_appearance(a.appearance);
        s.keyboard_layout = keys.layout;
        s.layout_shortcut = keys.shortcut;
        s.accent = *AccentChoice::ALL.get(b[19] as usize)?;
        s.wallpaper = wallpaper::preference::decode(&b[20..52])?;
        s.volume = f32::from_le_bytes(b[52..56].try_into().ok()?);
        s.cursor_size = f32::from_le_bytes(b[56..60].try_into().ok()?);
        s.look.blur = f32::from_le_bytes(b[60..64].try_into().ok()?);
        s.utc_offset = i16::from_le_bytes(b[64..66].try_into().ok()?);
        if !(0.0..=1.0).contains(&s.volume)
            || !(16.0..=64.0).contains(&s.cursor_size)
            || !(0.0..=2.0).contains(&s.look.blur)
            || !(-840..=840).contains(&s.utc_offset)
        {
            return None;
        }
        s.look.noise = b[66] != 0;
        s.look.animations = b[67] != 0;
        s.look.motion_pace = motion_pace;
        s.look.accent_cursor = b[68] != 0;
        s.show_fps = b[69] != 0;
        s.vsync = b[70] != 0;
        s.dnd = b[71] != 0;
        s.bottom = b[72] != 0;
        s.list_launcher = b[73] != 0;
        s.sounds = b[74] != 0;
        s.wifi = b[75] != 0;
        s.redact = b[77] != 0;
        s.media_policy.restore(b[78]);
        s.icon_style = super::IconStyle::from_index(b[76] as u32)?;
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_only_changes_the_version_and_last_byte_for_each_device_policy() {
        for flags in 0..=3 {
            let mut settings = Settings::default();
            settings.allow_camera_requests(flags & 1 == 0);
            settings.allow_microphone_requests(flags & 2 == 0);
            settings.look.animations = false;
            let old = settings.portable_bytes();
            assert_eq!(&old[..4], if flags == 0 { b"UI01" } else { b"UI02" });
            assert_eq!(old[78..], [flags, 0]);
            assert_eq!(Settings::from_portable(&old), Some(settings));
            for (pace, code) in [(MotionPace::Fast, 1), (MotionPace::Calm, 2)] {
                settings.look.motion_pace = pace;
                let mut expected = old;
                expected[..4].copy_from_slice(b"UI03");
                expected[79] = code;
                assert_eq!(settings.portable_bytes(), expected);
                assert_eq!(Settings::from_portable(&expected), Some(settings));
            }
            settings.look.motion_pace = MotionPace::Standard;
            assert_eq!(settings.portable_bytes(), old);
        }
    }

    #[test]
    fn portable_motion_rejects_reserved_bits_and_noncanonical_versions() {
        let mut b = Settings::default().portable_bytes();
        for (version, flags, code) in [
            (b"UI01", 0, 1), (b"UI01", 1, 0), (b"UI02", 1, 2), (b"UI02", 0, 0),
            (b"UI03", 0, 0), (b"UI03", 3, 0), (b"UI03", 0, 3), (b"UI03", 3, 255),
            (b"UI03", 4, 1), (b"UI03", 255, 2), (b"UI04", 0, 1),
        ] {
            b[..4].copy_from_slice(version);
            b[78] = flags;
            b[79] = code;
            assert_eq!(Settings::from_portable(&b), None);
        }
    }

    #[test]
    fn live_appearance_controls_and_audio_round_trip() {
        let mut s = Settings::default();
        s.accent = AccentChoice::Rose;
        s.icon_style = super::super::IconStyle::Tinted;
        s.sounds = false;
        s.volume = 0.22;
        s.cursor_size = 44.;
        s.look.animations = false;
        s.utc_offset = 330;
        s.bottom = true;
        s.dnd = true;
        s.redact = true;
        s.show_fps = false;
        for w in wallpaper::Wallpaper::ALL {
            s.wallpaper = w;
            assert_eq!(Settings::from_portable(&s.portable_bytes()), Some(s));
        }
    }
    #[test]
    fn device_request_blocks_round_trip_only_in_the_extended_profile() {
        let mut s = Settings::default();
        s.allow_camera_requests(false);
        s.allow_microphone_requests(false);
        let mut b = s.portable_bytes();
        assert!(b.starts_with(b"UI02"));
        assert_eq!(Settings::from_portable(&b), Some(s));
        for flags in [0, 4, 255] {
            b[78] = flags;
            assert!(Settings::from_portable(&b).is_none());
        }
    }
    #[test]
    fn malformed_settings_do_not_partially_apply() {
        let mut b = Settings::default().portable_bytes();
        for n in 0..b.len() {
            assert_eq!(Settings::from_portable(&b[..n]), None);
        }
        for index in 76..80 {
            b[index] = 3;
            assert_eq!(Settings::from_portable(&b), None);
            b[index] = 0;
        }
        assert_eq!(Settings::from_portable(&b).unwrap().icon_style, super::super::IconStyle::Color);
        b[52..56].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Settings::from_portable(&b), None);
    }
}
