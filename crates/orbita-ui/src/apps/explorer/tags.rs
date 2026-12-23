//! Path tags and optional icon overrides. Legacy work/archive lines retain
//! their exact spelling; an unsupported record blocks destructive rewrites.
use crate::icons::Icon;
use alloc::{collections::BTreeSet, string::String};
use orbita_abi::appearance::Language;

pub(crate) const FILE: &str = "/home/user/.orbita-tags";
const MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    Work,
    Archive,
    Favorite,
    Urgent,
    Personal,
    Design,
    Code,
    Media,
}

impl Tag {
    pub(super) const ALL: [Self; 8] = [
        Self::Work,
        Self::Archive,
        Self::Favorite,
        Self::Urgent,
        Self::Personal,
        Self::Design,
        Self::Code,
        Self::Media,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Archive => "archive",
            Self::Favorite => "favorite",
            Self::Urgent => "urgent",
            Self::Personal => "personal",
            Self::Design => "design",
            Self::Code => "code",
            Self::Media => "media",
        }
    }

    pub(super) fn title(self, lang: Language) -> &'static str {
        match self {
            Self::Work => lang.text("Рабочие", "Work"),
            Self::Archive => lang.text("Архив", "Archive"),
            Self::Favorite => lang.text("Избранное", "Favorites"),
            Self::Urgent => lang.text("Срочно", "Urgent"),
            Self::Personal => lang.text("Личные", "Personal"),
            Self::Design => lang.text("Дизайн", "Design"),
            Self::Code => lang.text("Разработка", "Code"),
            Self::Media => lang.text("Медиа", "Media"),
        }
    }
}

// The first eight icons also supply the defaults, in Tag::ALL order.
// Store a stable name in the file, independent of palette order.
pub(super) const ICONS: &[(&str, Icon, &str, &str)] = &[
    ("folder", Icon::IFolder, "Папка", "Folder"),
    ("archive", Icon::IArchive, "Архив", "Archive"),
    ("star", Icon::IStar, "Звезда", "Star"),
    ("bell", Icon::IBell, "Уведомление", "Alert"),
    ("user", Icon::IUser, "Профиль", "Profile"),
    ("palette", Icon::IPalette, "Палитра", "Palette"),
    ("code", Icon::ICode, "Код", "Code"),
    ("photo", Icon::IImage, "Фото", "Photo"),
    ("clock", Icon::IClock, "Часы", "Clock"),
    ("planet", Icon::IGlobe, "Планета", "Globe"),
    ("home", Icon::IHome, "Дом", "Home"),
    ("terminal", Icon::ITerminal, "Терминал", "Terminal"),
    ("audio", Icon::IVolume, "Аудио", "Audio"),
    ("link", Icon::ILink, "Ссылка", "Link"),
    ("file", Icon::IFile, "Файл", "File"),
    ("pencil", Icon::IPencil, "Карандаш", "Pencil"),
    ("lock", Icon::ILock, "Замок", "Lock"),
    ("orbit", Icon::IOrbit, "Орбита", "Orbit"),
    ("drive", Icon::IDrive, "Диск", "Drive"),
    ("download", Icon::IDownload, "Загрузка", "Download"),
];

#[derive(Default)]
pub(crate) struct Tags {
    entries: [BTreeSet<String>; Tag::ALL.len()],
    icons: [Option<usize>; Tag::ALL.len()],
    invalid: bool,
}

impl Tags {
    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let mut tags = Self::default();
        let Some(text) = (bytes.len() <= MAX_BYTES).then(|| core::str::from_utf8(bytes).ok()).flatten()
        else {
            tags.invalid = true;
            return tags;
        };
        for record in text.lines().filter(|s| !s.is_empty()) {
            if !tags.record(record) {
                tags.invalid = true;
            }
        }
        tags
    }

    fn record(&mut self, record: &str) -> bool {
        let Some((key, value)) = record.split_once('\t') else { return false };
        let Some(tag) = Tag::ALL.iter().position(|tag| tag.key() == key) else { return false };
        if let Some(icon) = value.strip_prefix("icon=") {
            let Some(i) = ICONS.iter().position(|choice| choice.0 == icon) else { return false };
            self.icons[tag] = Some(i);
        } else if valid(value) {
            self.entries[tag].insert(value.into());
        } else {
            return false;
        }
        true
    }

    pub(super) fn any(&self) -> bool {
        self.entries.iter().any(|set| !set.is_empty())
    }

    pub(crate) fn has(&self, tag: Tag, path: &str) -> bool {
        self.entries[tag as usize].contains(path)
    }

    pub(super) fn icon(&self, tag: Tag) -> Icon {
        ICONS[self.icons[tag as usize].unwrap_or(tag as usize)].1
    }

    pub(super) fn icon_serialized(mut self, tag: Tag, index: usize) -> Option<String> {
        ICONS.get(index)?;
        self.icons[tag as usize] = (index != tag as usize).then_some(index);
        self.serialize()
    }

    pub(crate) fn toggle_serialized(mut self, tag: Tag, path: &str) -> Option<String> {
        if !valid(path) || path.len() > MAX_BYTES {
            return None;
        }
        let target = &mut self.entries[tag as usize];
        if !target.remove(path) {
            target.insert(path.into());
        }
        self.serialize()
    }

    fn serialize(self) -> Option<String> {
        if self.invalid {
            return None;
        }
        let mut out = String::new();
        for tag in Tag::ALL {
            let key = tag.key();
            if let Some(icon) = self.icons[tag as usize] {
                let glyph = ICONS[icon].0;
                if key.len() + glyph.len() + 7 > MAX_BYTES - out.len() {
                    return None;
                }
                out.push_str(key);
                out.push_str("\ticon=");
                out.push_str(glyph);
                out.push('\n');
            }
            for path in &self.entries[tag as usize] {
                if key.len() + path.len() + 2 > MAX_BYTES - out.len() {
                    return None;
                }
                out.push_str(key);
                out.push('\t');
                out.push_str(path);
                out.push('\n');
            }
        }
        Some(out)
    }
}

fn valid(path: &str) -> bool {
    path.starts_with('/') && !path.chars().any(char::is_control)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_and_removes_literal_unicode_entries_with_a_bound() {
        let path = "/home/user/а $b'c";
        let bytes = Tags::default().toggle_serialized(Tag::Work, path).unwrap();
        let tags = Tags::decode(bytes.as_bytes());
        assert!(tags.has(Tag::Work, path));
        assert!(!tags.has(Tag::Archive, path));
        assert_eq!(tags.toggle_serialized(Tag::Work, path).as_deref(), Some(""));
        assert!(Tags::default().toggle_serialized(Tag::Archive, "/a\nb").is_none());
    }

    #[test]
    fn all_tags_and_chosen_icons_round_trip_with_legacy_lines() {
        let mut text = String::from("work\t/work.txt\narchive\t/save\n");
        for tag in Tag::ALL {
            let tags = Tags::decode(text.as_bytes());
            text = tags.toggle_serialized(tag, "/home/user/🏠").unwrap();
            let tags = Tags::decode(text.as_bytes());
            text = tags.icon_serialized(tag, ICONS.len() - 1).unwrap();
        }
        let tags = Tags::decode(text.as_bytes());
        assert!(tags.has(Tag::Work, "/work.txt"));
        assert!(tags.has(Tag::Archive, "/save"));
        for tag in Tag::ALL {
            assert!(tags.has(tag, "/home/user/🏠"));
            assert_eq!(tags.icon(tag), Icon::IDownload);
        }
        let restored = tags.icon_serialized(Tag::Archive, 1).unwrap();
        assert_eq!(Tags::decode(restored.as_bytes()).icon(Tag::Archive), Icon::IArchive);
        assert!(!restored.contains("archive\ticon="));
    }

    #[test]
    fn invalid_or_oversized_metadata_cannot_be_rewritten() {
        for invalid in ["archive\ticon=unknown", "invalid", "work\trelative", &"a".repeat(MAX_BYTES + 1)] {
            assert!(Tags::decode(invalid.as_bytes()).toggle_serialized(Tag::Work, "/ok").is_none());
            assert!(Tags::decode(invalid.as_bytes()).icon_serialized(Tag::Code, 2).is_none());
        }
        assert!(Tags::default().icon_serialized(Tag::Code, ICONS.len()).is_none());
        assert!(Tags::default().toggle_serialized(Tag::Work, &"/".repeat(MAX_BYTES)).is_none());
    }
}
