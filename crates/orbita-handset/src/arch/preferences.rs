//! Reuse the exact desktop decoders. Each file is bounded and independently
//! validated. A corrupt record must not reset other preferences.
use orbita_abi::appearance::Snapshot;
use orbita_ui::{
    Desktop,
    input::layout_shortcut::LayoutPreference,
    shell::{profile, wallpaper::preference},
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
        if let Some(bytes) = d.sys.read_limited(WALL, preference::RECORD_BYTES)
            && let Some(preset) = preference::decode(&bytes)
        {
            d.restore_wallpaper(preset);
        }
    }
    pub fn capture(d: &Desktop) -> Self {
        Self {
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
        let value = Self::capture(d);
        if value == *self {
            return;
        }
        for (key, old, new) in [
            (MODE, &mut self.appearance[..], &value.appearance[..]),
            (DESKTOP, &mut self.profile[..], &value.profile[..]),
            (WALL, &mut self.wallpaper[..], &value.wallpaper[..]),
            (KEYS, &mut self.layout[..], &value.layout[..]),
        ] {
            if old != new && d.sys.write_file(key, new).is_ok() {
                old.copy_from_slice(new);
            }
        }
    }
}
