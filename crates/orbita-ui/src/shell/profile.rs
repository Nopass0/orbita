//! Validated desktop preferences independent from the language and layout records.
use super::{Desktop, Settings};
use crate::{
    anim::Ease,
    gfx::bitmap::{BitmapWallpaper, crc32},
    system::parent_path,
    tokens::{AccentChoice, Theme, motion},
};
use alloc::{string::String, sync::Arc};

/// Exact size of the current record including its checksum. Older v1
/// records (24 bytes) remain readable and default to unity channel gain.
pub const SIZE: usize = 28;
const BACKGROUND_PATH: &str = "/home/user/.orbita-background";

/// Save compact preferences. The existing theme, layout and preset keep their records.
pub fn encode(settings: &Settings) -> [u8; SIZE] {
    let s = settings;
    let mut bytes = [0; SIZE];
    bytes[..5].copy_from_slice(b"OBDP\x02");
    bytes[5] = s.accent.index() as u8;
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
    let checksum = crc32(&bytes[..24]);
    bytes[24..].copy_from_slice(&checksum.to_le_bytes());
    bytes
}

/// Apply a complete valid record or leave the previous settings intact.
pub fn restore(s: &mut Settings, b: &[u8]) -> bool {
    let (levels, muted) = match b.len() {
        24 if b.starts_with(b"OBDP\x01") && b[17..20] == [0; 3] => ([100; 6], false),
        SIZE if b.starts_with(b"OBDP\x02")
            && b[23] >> 1 <= 5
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
        || b[16] > 2
        || b[5] as usize >= AccentChoice::ALL.len()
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
    s.accent = AccentChoice::from_index(b[5] as usize);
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
    s.ui_percent = if b.len() == SIZE {
        [0, 100, 125, 150, 175, 200][usize::from(b[23] >> 1)]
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

pub(super) struct Background {
    pub(super) key: u32,
    pub(super) image: Arc<BitmapWallpaper>,
}

impl Desktop {
    fn load_background(&mut self, path: &str) -> Result<Background, String> {
        let invalid = "Выберите PNG или JPEG в домашней папке, до 1920×1080 и 8 МиБ";
        if !path.starts_with("/home/user/")
            || path.len() > 1024
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .skip(1)
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(invalid.into());
        }
        let name = path.rsplit('/').next().unwrap_or("");
        if !self
            .sys
            .list_dir(&parent_path(path))?
            .iter()
            .any(|e| !e.is_dir && e.name == name && e.size <= 8 * 1024 * 1024)
        {
            return Err(invalid.into());
        }
        let bytes = self.sys.read_file(path)?;
        let image = BitmapWallpaper::picture(&bytes).ok_or_else(|| String::from(invalid))?;
        Ok(Background {
            key: crc32(&bytes),
            image: Arc::new(image),
        })
    }

    /// Reopen an explicit choice at login, falling back to the preset if missing.
    pub fn restore_background(&mut self) {
        if self.settings.custom_wallpaper {
            self.custom = self
                .sys
                .read_file(BACKGROUND_PATH)
                .ok()
                .and_then(|raw| self.load_background(core::str::from_utf8(&raw).ok()?).ok());
            self.settings.custom_wallpaper = self.custom.is_some();
        }
    }

    pub(super) fn choose_background(&mut self, path: &str) -> Result<(), String> {
        let image = self.load_background(path)?;
        self.sys.write_file(BACKGROUND_PATH, path.as_bytes())?;
        self.custom = Some(image);
        self.settings.custom_wallpaper = true;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Palette {
    endpoints: Option<(Theme, Theme)>,
    start: f64,
}

impl Palette {
    pub(super) fn sample(&mut self, target: Theme, now: f64, animate: bool) -> Theme {
        let (from, to) = *self.endpoints.get_or_insert((target, target));
        if !animate {
            self.endpoints = Some((target, target));
            return target;
        }
        let k = ((now - self.start) as f32 / motion::BASE).clamp(0., 1.);
        let current = if k >= 1. || from == to {
            to
        } else {
            from.blend(to, Ease::Soft.apply(k))
        };
        if to != target {
            self.endpoints = Some((current, target));
            self.start = now;
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{DARK, LIGHT};

    #[test]
    fn validated_preferences_are_atomic_and_leave_theme_alone() {
        let mut old = Settings::default();
        old.warmth = 60;
        old.ui_percent = 125;
        old.quiet_apps = 0b10001;
        old.utc_offset = 345;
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
    fn palette_retarget_starts_at_current_color_and_reduced_motion_finishes_now() {
        let mut palette = Palette::default();
        assert_eq!(palette.sample(DARK, 1., true), DARK);
        assert_eq!(palette.sample(LIGHT, 2., true), DARK);
        let half = palette.sample(LIGHT, 2.12, true);
        assert_ne!(half, LIGHT);
        assert_ne!(half, DARK);
        let other = DARK.with_accent(AccentChoice::Rose);
        assert_eq!(palette.sample(other, 2.12, true), half);
        assert_eq!(palette.sample(other, 2.13, false), other);
        assert_eq!(palette.sample(other, 3., true), other);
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
