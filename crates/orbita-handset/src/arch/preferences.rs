//! Reuse the exact desktop decoders. Each file is bounded and independently
//! validated. A corrupt record must not reset other preferences.
use orbita_abi::appearance::Snapshot;
use orbita_ui::{
    Desktop,
    input::layout_shortcut::LayoutPreference,
    shell::{Settings, Wallpaper, profile, wallpaper::preference},
    tokens::ThemeMode,
};
const MODE: &str = "/home/user/.orbita-appearance";
const DESKTOP: &str = "/home/user/.orbita-profile";
const WALL: &str = "/home/user/.orbita-wallpaper";
const KEYS: &str = "/home/user/.orbita-layout";

#[derive(PartialEq)]
pub struct Preferences {
    appearance: [u8; 8],
    profile: [u8; profile::SIZE],
    wallpaper: [u8; preference::RECORD_BYTES],
    layout: [u8; LayoutPreference::SIZE],
    // /home/user is a mount. Never copy a previous user's values to the
    // newly selected physical home, including when its settings are absent.
    home: Option<u64>,
    revision: Option<u64>,
    current: Settings,
    preset: Wallpaper,
    dirty: bool,
}

impl Preferences {
    pub fn restore(d: &mut Desktop) {
        if let Some(bytes) = d.sys.read_limited(MODE, 8)
            && let Ok(bytes) = bytes.try_into()
            && let Some(value) = Snapshot::decode(u64::from_le_bytes(bytes))
            && value.revision == 0
        {
            d.settings.set_appearance(value.appearance);
            log!("ARM64 restored theme={}", value.appearance.theme.key());
        }
        if let Some(bytes) = d.sys.read_limited(DESKTOP, profile::SIZE) {
            profile::restore(&mut d.settings, &bytes);
        }
        if let Some(bytes) = d.sys.read_limited(KEYS, LayoutPreference::SIZE)
            && let Some(pref) = LayoutPreference::decode(&bytes)
        {
            d.settings.keyboard_layout = pref.layout;
            d.settings.layout_shortcut = pref.shortcut;
        }
        let fallback = if d.settings.mode == ThemeMode::Light {
            Wallpaper::LumenDay
        } else {
            Wallpaper::Lumen
        };
        let preset = d
            .sys
            .read_limited(WALL, preference::RECORD_BYTES)
            .and_then(|bytes| preference::decode(&bytes))
            .unwrap_or(fallback);
        d.restore_wallpaper(preset);
        if !d.sign_in_active() {
            d.restore_background();
        }
    }

    fn home(d: &Desktop) -> Option<u64> {
        d.sys.file_stamp("/home/user").map(|(inode, _)| inode)
    }

    pub fn capture(d: &Desktop) -> Self {
        Self {
            home: Self::home(d),
            revision: d.sys.fs_revision(),
            current: d.settings,
            preset: d.committed_wallpaper(),
            dirty: false,
            appearance: Snapshot {
                appearance: d.settings.appearance(),
                revision: 0,
            }
            .encode()
            .to_le_bytes(),
            profile: profile::encode(&d.settings),
            wallpaper: preference::encode(d.committed_wallpaper()),
            layout: LayoutPreference {
                layout: d.settings.keyboard_layout,
                shortcut: d.settings.layout_shortcut,
            }
            .encode(),
        }
    }

    pub fn save(&mut self, d: &mut Desktop) {
        let revision = d.sys.fs_revision();
        if revision.is_none() || revision != self.revision {
            let Some(home) = Self::home(d) else {
                return;
            };
            if Some(home) != self.home {
                d.settings = Settings::default();
                Self::restore(d);
                if !d.sign_in_active() {
                    d.prepare_initial_background();
                }
                *self = Self::capture(d);
                return;
            }
            self.revision = revision;
        }
        if d.sign_in_active()
            || (!self.dirty && self.current == d.settings && self.preset == d.committed_wallpaper())
        {
            return;
        }
        let value = Self::capture(d);
        self.current = value.current;
        self.preset = value.preset;
        self.dirty = false;
        for (key, old, new) in [
            (MODE, &mut self.appearance[..], &value.appearance[..]),
            (DESKTOP, &mut self.profile[..], &value.profile[..]),
            (WALL, &mut self.wallpaper[..], &value.wallpaper[..]),
            (KEYS, &mut self.layout[..], &value.layout[..]),
        ] {
            if old != new {
                if d.sys.write_file(key, new).is_ok() {
                    old.copy_from_slice(new);
                } else {
                    self.dirty = true;
                }
            }
        }
    }
}
