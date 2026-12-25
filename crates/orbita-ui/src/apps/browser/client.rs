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
    pub(super) fn identity(&mut self) -> BrowserClient {
        self.resources.client = self.device.profile(self.language, self.prefs);
        self.resources.identity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
