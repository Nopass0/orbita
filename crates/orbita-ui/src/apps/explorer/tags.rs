//! Bounded metadata for two tags, keyed by literal absolute paths.
use alloc::{string::String, collections::BTreeSet};

pub(crate) const FILE: &str = "/home/user/.orbita-tags";
const MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag { Work, Archive }

impl Tag {
    pub(crate) fn title(self, lang: orbita_abi::appearance::Language) -> &'static str {
        match self { Self::Work => lang.text("Рабочие", "Work"), Self::Archive => lang.text("Архив", "Archive") }
    }
}

#[derive(Default)]
pub(crate) struct Tags { work: BTreeSet<String>, archive: BTreeSet<String> }

impl Tags {
    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let mut tags = Self::default();
        if bytes.len() > MAX_BYTES { return tags; }
        if let Ok(s) = core::str::from_utf8(bytes) {
            for record in s.lines() {
                let Some((key, path)) = record.split_once('\t') else { continue };
                let set = match key { "work" => &mut tags.work, "archive" => &mut tags.archive, _ => continue };
                if valid(path) { set.insert(path.into()); }
            }
        }
        tags
    }

    pub(crate) fn has(&self, tag: Tag, path: &str) -> bool {
        match tag { Tag::Work => &self.work, Tag::Archive => &self.archive }.contains(path)
    }

    pub(crate) fn toggle_serialized(mut self, tag: Tag, path: &str) -> Option<String> {
        if !valid(path) { return None; }
        let target = match tag { Tag::Work => &mut self.work, Tag::Archive => &mut self.archive };
        if !target.remove(path) { target.insert(path.into()); }
        let mut out = String::new();
        for (key, paths) in [("work", self.work), ("archive", self.archive)] {
            for path in paths {
                if key.len() + path.len() + 2 > MAX_BYTES - out.len() { return None; }
                out.push_str(key);
                out.push('\t');
                out.push_str(&path);
                out.push('\n');
            }
        }
        Some(out)
    }
}

fn valid(path: &str) -> bool { path.starts_with('/') && !path.chars().any(char::is_control) }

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
}
