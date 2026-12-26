//! Generate the same settings records as Orbita's running desktop.
use crate::{Error, Result};
use alloc::vec::Vec;
use orbita_abi::appearance::{Appearance, Language, Snapshot, Theme};
use orbita_ui::{
    input::layout_shortcut::{KeyboardLayout, LayoutPreference},
    shell::{Settings, accounts, profile, timezone::Region},
};
use zeroize::Zeroizing;

/// Chosen before installation. Network adapters stay disabled unless
/// Ethernet was explicitly selected. No firmware network access is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    /// Language used by the installer and the graphical session.
    pub language: Language,
    /// Desktop theme.
    pub theme: Theme,
    /// Initial hardware layout, independent of displayed labels.
    pub keyboard: KeyboardLayout,
    /// An IANA time zone. None is UTC.
    pub region: Option<Region>,
    /// Enable supported Ethernet adapters in the installed OS.
    pub ethernet: bool,
    /// Skip motion and transfer that preference to the desktop.
    pub reduce_motion: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::Russian,
            theme: Theme::Light,
            keyboard: KeyboardLayout::English,
            region: Region::find("Europe/Moscow"),
            ethernet: false,
            reduce_motion: false,
        }
    }
}

/// Only fresh, validated settings can be written during installation.
pub struct Records {
    owner: Zeroizing<Vec<u8>>,
    profile: [u8; profile::SIZE],
    appearance: [u8; 8],
    layout: [u8; LayoutPreference::SIZE],
    pub(crate) ethernet: bool,
}

impl Preferences {
    /// Encode settings with an Argon2id owner record. Supply firmware entropy
    /// for the salt. No caller-provided path, file or script is accepted.
    pub fn provision(self, name: &str, secret: &str, pin: bool, salt: [u8; 16]) -> Result<Records> {
        let owner = accounts::provision_owner(name, secret, pin, salt).ok_or(Error::Profile)?;
        let mut desktop = Settings {
            language: self.language,
            keyboard_layout: self.keyboard,
            region: self.region,
            ..Settings::default()
        };
        desktop.look.animations = !self.reduce_motion;
        let profile = profile::encode(&desktop);
        let appearance = Snapshot {
            revision: 0,
            appearance: Appearance {
                theme: self.theme,
                language: self.language,
            },
        }
        .encode()
        .to_le_bytes();
        let layout = LayoutPreference {
            layout: self.keyboard,
            ..LayoutPreference::default()
        }
        .encode();
        Ok(Records {
            owner,
            profile,
            appearance,
            layout,
            ethernet: self.ethernet,
        })
    }
}
impl Records {
    pub(crate) fn files(&self) -> [(&'static str, &[u8]); 4] {
        [
            ("/.orbita-accounts.dat", &self.owner),
            ("/etc/orbita-desktop.dat", &self.profile),
            ("/etc/orbita-appearance.dat", &self.appearance),
            ("/etc/orbita-keyboard-layout.dat", &self.layout),
        ]
    }
}
