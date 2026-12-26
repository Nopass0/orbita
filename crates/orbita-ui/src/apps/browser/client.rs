//! The shell passes a device profile before even the first navigation.
//! A region is derived only with explicit opt-in, never from a network.
//! The country is all that can leave this module. No city, UTC offset,
//! IANA location, accounts or installed language packs reach the site.
use super::{Tab, profile::Preferences};
use crate::{
    shell::{Settings, timezone::Region},
    tokens::ThemeMode,
};
use orbita_abi::appearance::Language;
use orbita_web::BrowserClient;

const COUNTRIES: &[(&str, &str)] = include!("../../../../../assets/apps/browser/v1/regions.in");

fn country(region: Option<Region>) -> &'static str {
    let Some(region) = region else {
        return "";
    };
    COUNTRIES
        .binary_search_by_key(&region.name(), |p| p.0)
        .ok()
        .map_or("", |i| COUNTRIES[i].1)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Device {
    pub mobile: bool,
    pub dark: bool,
    pub reduced: bool,
    region: Option<Region>,
}

impl Device {
    pub fn read(settings: &Settings, mobile: bool) -> Self {
        Self {
            mobile,
            dark: settings.mode == ThemeMode::Dark,
            reduced: !settings.look.animations,
            region: settings.region,
        }
    }

    pub fn profile(self, language: Language, prefs: Preferences) -> BrowserClient {
        let mut client = BrowserClient::default();
        client.english = language == Language::English;
        client.mobile = self.mobile;
        client.dark = self.dark;
        client.reduced = self.reduced;
        client.allow_hints = prefs.hints;
        if prefs.regional {
            client.with_region(country(self.region))
        } else {
            client
        }
    }
}

impl Tab {
    // One private profile survives same-tab navigation. Its policy id
    // cannot collide with an asset group issued to any other document.
    pub(super) fn network_profile(&mut self) -> BrowserClient {
        let mut profile = self.device.profile(self.language, self.prefs);
        if self.private {
            if self.transport_partition == 0 {
                self.transport_partition =
                    super::resources::Resources::fresh_group().unwrap_or(u64::MAX);
            }
            profile.transport_partition = self.transport_partition;
        }
        profile
    }

    pub(super) fn release_profile(&mut self, sys: &mut dyn crate::system::SystemPort) {
        let partition = core::mem::take(&mut self.transport_partition);
        if partition != 0 && partition != u64::MAX {
            sys.http_close_assets(partition);
        }
    }

    pub(super) fn identity(&mut self) -> BrowserClient {
        self.resources.client = self.network_profile();
        self.resources.identity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_transport_ids_are_distinct_from_an_asset_or_tab_slot() {
        let mut normal = Tab::blank(7);
        let mut private = Tab::blank(7);
        let mut peer = Tab::blank(7);
        private.private = true;
        peer.private = true;
        let regular = normal.identity();
        let first = private.identity();
        let other = peer.identity();
        assert_eq!(regular.transport_partition, 0);
        assert_ne!(first.transport_partition, 0);
        assert_ne!(first.transport_partition, other.transport_partition);
        assert_ne!(first.transport_partition, first.document);
        assert_ne!(first.transport_partition, regular.document);
        private.resources = Default::default();
        let next = private.identity();
        assert_ne!(next.document, first.document);
        assert_eq!(first.transport_partition, next.transport_partition);
        private.release_profile(&mut crate::system::NullSystem);
        assert_ne!(
            private.identity().transport_partition,
            first.transport_partition
        );
    }

    #[test]
    fn region_disclosure_requires_an_explicit_setting_and_a_real_location() {
        assert_eq!(COUNTRIES.len(), 418);
        for (name, cc) in COUNTRIES {
            let region = Region::find(name).unwrap();
            assert_eq!(country(Some(region)), *cc);
            assert_eq!(cc.len(), 2);
        }
        for (name, expected) in [
            ("Europe/Moscow", "RU"),
            ("America/Toronto", "CA"),
            ("Pacific/Auckland", "NZ"),
            ("Asia/Kathmandu", "NP"),
        ] {
            let mut settings = Settings::default();
            settings.region = Region::find(name);
            settings.mode = ThemeMode::Dark;
            settings.look.animations = false;
            let d = Device::read(&settings, true);
            let mut p = Preferences::default();
            let standard = d.profile(Language::Russian, p);
            assert_eq!(standard.language(), "ru");
            assert_eq!(standard.region(), "");
            assert!(standard.mobile && standard.reduced && standard.dark && standard.allow_hints);
            p.regional = true;
            p.hints = false;
            let explicit = d.profile(Language::English, p);
            assert_eq!(explicit.language(), "en");
            assert_eq!(explicit.region(), expected);
            assert!(!explicit.allow_hints);
            assert_eq!(Device::default().profile(Language::English, p).region(), "");
        }
    }
}
