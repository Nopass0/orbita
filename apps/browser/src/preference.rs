//! Browser-owned engine preference. A saved value is an enum, never a
//! command, package name or path provided by a visited document.
use super::{HISTORY, HOME, SAVED, net, workspace};
use std::{fs, io::Read, path::Path};

pub(super) fn profile_address(value: &str) -> Option<url::Url> {
    let raw = value.strip_prefix("servo:")?;
    if value.len() > 4096 || raw.contains(['\\', '\n', '\r', '\t']) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (net::valid(&url) && url.as_str().len() <= 4090).then_some(url)
}

const NAME: &str = ".browser-engine";

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Engine {
    #[default]
    Native,
    Servo,
    Media,
}

impl Engine {
    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "native" => Some(Self::Native),
            "servo" if cfg!(feature = "servo-abi") => Some(Self::Servo),
            "servo-media" if cfg!(feature = "servo-abi") => Some(Self::Media),
            _ => None,
        }
    }

    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Servo => "servo",
            Self::Media => "servo-media",
        }
    }

    pub(super) fn load(root: Option<&Path>) -> Self {
        root.and_then(|path| fs::File::open(path.join(NAME)).ok())
            .and_then(|file| {
                let mut value = String::new();
                file.take(32).read_to_string(&mut value).ok()?;
                Self::parse(&value)
            })
            .unwrap_or_default()
    }

    pub(super) fn save(self, root: Option<&Path>) -> bool {
        root.is_none_or(|path| fs::write(path.join(NAME), self.token()).is_ok())
    }

    /// Only resolve an address entered by the user or a locally generated
    /// start-page link. HTTP redirects and page scripts stay with their engine.
    pub(super) fn address(self, text: &str) -> Option<String> {
        let value = text.trim();
        if self == Self::Native
            || matches!(value, "" | HOME | HISTORY | SAVED)
            || value.starts_with("servo:")
        {
            return None;
        }
        let url = net::address(value)?;
        Some(format!("servo:{url}"))
    }

    /// A menu selection reopens a web location by GET only. Never replay a
    /// click, form body, page script, inspector request or saved credentials.
    pub(super) fn reopen(self, value: &str) -> Option<String> {
        let url =
            profile_address(value).or_else(|| url::Url::parse(value).ok().filter(net::valid))?;
        Some(if self == Self::Native {
            url.to_string()
        } else {
            format!("servo:{url}")
        })
    }

    /// The optional window-private header precedes the SDK document only.
    /// It is not part of any site-owned text, URL or JavaScript API.
    pub(super) fn reply(self, mut response: String) -> String {
        if self != Self::Native && response.starts_with("OD") {
            let prefix = match self {
                Self::Media => "engine:servo-media\n",
                _ => "engine:servo\n",
            };
            if response.len() + prefix.len() <= workspace::LIMIT {
                response.insert_str(0, prefix);
            }
        }
        response
    }
}

#[cfg(all(test, feature = "servo-abi"))]
mod tests {
    use super::*;
    use crate::{Browser, Language, Role};

    #[test]
    fn menu_selects_a_measured_interactive_session_including_local_search() {
        let mut browser = Browser::new(None, Language::English);
        browser.handle("open", HOME);
        for mode in [Engine::Servo, Engine::Media] {
            let reply = browser.handle("engine", mode.token());
            assert!(reply.starts_with("OD"));
            assert_eq!(browser.preferred, mode);
            assert!(browser.servo.interactive);
            assert_eq!(browser.servo.media, mode == Engine::Media);
            assert_eq!(browser.handle("open", "example.org"), "servo-measure");
            let target = browser.servo.measured("980,640,0,0").unwrap();
            assert_eq!(target, "servo:https://example.org/");
            assert_eq!(
                browser.handle("submit", "0\n0\tsearch text"),
                "servo-measure"
            );
            let search = browser.servo.measured("980,640,0,0").unwrap();
            assert_eq!(search, format!("servo:{}?q=search+text", net::SEARCH));
            let location = "https://example.org/saved";
            browser.document.push(Role::Link, "Saved", location);
            let index = browser.document.page.runs.len() - 1;
            assert_eq!(browser.handle("link", &index.to_string()), "servo-measure");
            assert_eq!(
                browser.servo.measured("980,640,0,0").unwrap(),
                format!("servo:{location}")
            );
        }
        assert!(browser.handle("engine", "bad").starts_with("error"));
        assert_eq!(browser.preferred, Engine::Media);
        browser.handle("engine", "native");
        assert!(!browser.servo.interactive && !browser.servo.media);
        assert_eq!(browser.preferred, Engine::Native);
    }

    #[test]
    fn preference_validates_only_exact_names_and_keeps_private_schemes_local() {
        for invalid in [
            "",
            "file:///x",
            "servo:exec",
            "servo\n",
            "servo-media-fixture",
            "Servo",
        ] {
            assert!(Engine::parse(invalid).is_none());
            assert!(Engine::Media.reopen(invalid).is_none());
        }
        for local in [HOME, HISTORY, SAVED, "", "servo:https://example.org/"] {
            assert!(Engine::Servo.address(local).is_none());
        }
        assert!(
            Engine::Media
                .address("https://test:password@example.org/")
                .is_none()
        );
        assert!(Engine::Native.address("https://example.org/").is_none());
        assert_eq!(
            Engine::Native
                .reopen("servo:https://example.org/")
                .as_deref(),
            Some("https://example.org/")
        );
        assert_eq!(
            Engine::Media.reopen("https://example.org/").as_deref(),
            Some("servo:https://example.org/")
        );
        assert_eq!(Engine::Media.reply("servo-measure".into()), "servo-measure");
        assert_eq!(Engine::Servo.reply("idle\n200".into()), "idle\n200");
        assert_eq!(Engine::Native.reply("OD1".into()), "OD1");
        assert_eq!(Engine::Media.reply("OD2".into()), "engine:servo-media\nOD2");
    }

    #[test]
    fn persisted_engine_is_loaded_for_the_next_process_and_corrupt_data_defaults_to_native() {
        let root =
            std::env::temp_dir().join(format!("orbita-browser-engine-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut browser = Browser::new(Some(root.clone()), Language::English);
        assert_eq!(browser.preferred, Engine::Native);
        browser.handle("engine", "servo-media");
        let browser = Browser::new(Some(root.clone()), Language::Russian);
        assert_eq!(browser.preferred, Engine::Media);
        assert!(browser.servo.interactive && browser.servo.media);
        fs::write(root.join(NAME), "servo\n--fixture").unwrap();
        assert_eq!(Engine::load(Some(&root)), Engine::Native);
        fs::remove_file(root.join(NAME)).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}

#[cfg(all(test, not(feature = "servo-abi")))]
#[test]
fn native_delivery_never_selects_an_absent_profile_or_loses_saved_links() {
    assert_eq!(Engine::parse("native"), Some(Engine::Native));
    assert_eq!(Engine::parse("servo"), None);
    assert_eq!(Engine::parse("servo-media"), None);
    assert_eq!(super::saved_address("servo:https://example.org/a").as_deref(), Some("https://example.org/a"));
    assert!(super::saved_address("servo:file:///tmp/a").is_none());
    assert!(super::saved_address("servo:https://user:pass@example.org/").is_none());
}
