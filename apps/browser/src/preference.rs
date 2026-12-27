//! Browser-owned engine preference. A saved value is an enum, never a
//! command, package name or path provided by a visited document.
use super::net;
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
}

impl Engine {
    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "native" => Some(Self::Native),
            _ => None,
        }
    }

    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Native => "native",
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

    /// Recover old local bookmarks as ordinary validated web URLs. Never
    /// execute an engine name, profile command or filesystem path.
    pub(super) fn reopen(self, value: &str) -> Option<String> {
        profile_address(value).or_else(|| url::Url::parse(value).ok().filter(net::valid))
            .map(String::from)
    }
}

#[cfg(test)]
#[test]
fn native_delivery_never_selects_an_absent_profile_or_loses_saved_links() {
    assert_eq!(Engine::parse("native"), Some(Engine::Native));
    assert_eq!(Engine::parse("servo"), None);
    assert_eq!(Engine::parse("servo-media"), None);
    assert_eq!(super::saved_address("servo:https://example.org/a").as_deref(), Some("https://example.org/a"));
    assert!(super::saved_address("servo:file:///tmp/a").is_none());
    assert!(super::saved_address("servo:https://user:pass@example.org/").is_none());
}
