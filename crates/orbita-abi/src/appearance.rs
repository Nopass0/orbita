//! Versioned, read-only appearance values shared by the OS and applications.

/// Appearance theme selected by the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Dark surfaces.
    #[default]
    Dark,
    /// Light surfaces.
    Light,
}

impl Theme {
    /// Stable name for logs, configuration and style selection.
    pub const fn key(self) -> &'static str {
        match self { Self::Dark => "dark", Self::Light => "light" }
    }
}

/// Preferred application language. A program may keep its own fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    /// Russian (the original desktop default).
    #[default]
    Russian,
    /// English.
    English,
}

impl Language {
    /// Stable two-letter language key: `ru` or `en`.
    pub const fn key(self) -> &'static str {
        match self { Self::Russian => "ru", Self::English => "en" }
    }

    /// Parse a stable language key; unknown values are not treated as a change.
    pub fn from_key(key: &str) -> Option<Self> {
        match key { "ru" => Some(Self::Russian), "en" => Some(Self::English), _ => None }
    }

    /// Choose one of two translations without allocating or changing fallback.
    pub const fn text<'a>(self, russian: &'a str, english: &'a str) -> &'a str {
        match self { Self::Russian => russian, Self::English => english }
    }
}

/// The same theme and language observed at one revision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Appearance {
    /// Selected theme.
    pub theme: Theme,
    /// User's language preference, not a promise every screen is translated.
    pub language: Language,
}

/// A read-only appearance generation valid for the current boot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// A consistent copy of the appearance preferences.
    pub appearance: Appearance,
    /// Changes when either setting changes; compare for equality, not ordering.
    /// This field is not persisted and wraps after 2^32 updates.
    pub revision: u32,
}

impl Snapshot {
    const TAG: u64 = 0x4f52_0100_0000_0000;
    const TAG_MASK: u64 = 0xffff_ffff_0000_0000;
    // Use the lower 32 bits for revision, retaining a tagged second byte
    // for the two flags. Old kernels return an untagged status.
    const FLAGS_MASK: u64 = 0x0000_00ff_0000_0000;
    const HEADER_MASK: u64 = Self::TAG_MASK & !Self::FLAGS_MASK;

    /// Encode version 1 in a single register: header, two flags and revision.
    /// Example: `Snapshot::decode(Snapshot::default().encode())` returns the default.
    pub const fn encode(self) -> u64 {
        let theme = matches!(self.appearance.theme, Theme::Light) as u64;
        let lang = matches!(self.appearance.language, Language::English) as u64;
        Self::TAG | (((theme | (lang << 1)) & 3) << 32) | self.revision as u64
    }

    /// Decode a snapshot from a kernel register; unsupported or malformed
    /// values return `None` rather than inventing a default.
    pub const fn decode(value: u64) -> Option<Self> {
        let flags = ((value & Self::FLAGS_MASK) >> 32) as u8;
        if value & Self::HEADER_MASK != Self::TAG & Self::HEADER_MASK || flags & !3 != 0 {
            return None;
        }
        Some(Self {
            appearance: Appearance {
                theme: if flags & 1 != 0 { Theme::Light } else { Theme::Dark },
                language: if flags & 2 != 0 { Language::English } else { Language::Russian },
            },
            revision: value as u32,
        })
    }

    /// Return the next state; a repeated value does not invalidate a client.
    pub fn updated(self, appearance: Appearance) -> Self {
        if self.appearance == appearance { self }
        else { Self { appearance, revision: self.revision.wrapping_add(1) } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_snapshot_accepts_each_pair_and_rejects_status_or_future_version() {
        for theme in [Theme::Dark, Theme::Light] {
            for language in [Language::Russian, Language::English] {
                for revision in [0, 42, u32::MAX] {
                    let expected = Snapshot { appearance: Appearance { theme, language }, revision };
                    assert_eq!(Snapshot::decode(expected.encode()), Some(expected));
                }
            }
        }
        for invalid in [0, 4, u64::MAX, Snapshot::default().encode() ^ (1 << 47),
                        Snapshot::default().encode() | (1 << 34)] {
            assert_eq!(Snapshot::decode(invalid), None);
        }
    }

    #[test]
    fn generation_changes_only_with_value() {
        let first = Snapshot { revision: u32::MAX, ..Snapshot::default() };
        assert_eq!(first.updated(first.appearance), first);
        assert_eq!(first.updated(Appearance { theme: Theme::Light, language: Language::English }).revision, 0);
    }
}
