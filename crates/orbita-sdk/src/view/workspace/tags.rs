//! Bounded metadata for two tags, keyed by literal absolute paths.
use alloc::{string::String, collections::BTreeSet};

/// Per-user tag index shared by the desktop and the Explorer process.
pub const FILE: &str = "/home/user/.orbita-tags";
const MAX_BYTES: usize = 32 * 1024;

/// A supported file tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// Working documents.
    Work,
    /// Archived documents.
    Archive,
}

impl Tag {
    /// Localized menu title.
    pub fn title(self, lang: orbita_abi::appearance::Language) -> &'static str {
        match self { Self::Work => lang.text("Рабочие", "Work"), Self::Archive => lang.text("Архив", "Archive") }
    }
}

/// Bounded tag index, retaining literal UTF-8 paths.
#[derive(Default)]
pub struct Tags { work: BTreeSet<String>, archive: BTreeSet<String> }

impl Tags {
    /// Read an index, ignoring invalid records.
    pub fn decode(bytes: &[u8]) -> Self {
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

    /// Test one absolute path for membership.
    pub fn has(&self, tag: Tag, path: &str) -> bool {
        match tag { Tag::Work => &self.work, Tag::Archive => &self.archive }.contains(path)
    }

    /// Return a complete replacement index if the toggle fits.
    pub fn toggle_serialized(mut self, tag: Tag, path: &str) -> Option<String> {
        if !valid(path) { return None; }
        let target = match tag { Tag::Work => &mut self.work, Tag::Archive => &mut self.archive };
        if !target.remove(path) { target.insert(path.into()); }
        self.serialize()
    }

    /// Carry tags along with a completed move, including tagged descendants.
    /// Return no bytes if the existing index is unaffected.
    pub fn moved(mut self, plan: &super::transfer::Move) -> Option<String> {
        let mut changed = false;
        for group in [&mut self.work, &mut self.archive] {
            for path in core::mem::take(group) {
                if let Some(new) = plan.relocated(&path) {
                    changed = true;
                    group.insert(new);
                } else {
                    group.insert(path);
                }
            }
        }
        if changed { self.serialize() } else { None }
    }

    fn serialize(self) -> Option<String> {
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
    fn move_updates_tagged_descendants_and_keeps_prefix_siblings() {
        let plan = super::super::transfer::Move::parse("/a\n/b\ndoc").unwrap();
        let index = Tags::decode(b"work\t/a/doc\narchive\t/a/doc/part\nwork\t/a/docs\n");
        let moved = Tags::decode(index.moved(&plan).unwrap().as_bytes());
        assert!(moved.has(Tag::Work, "/b/doc"));
        assert!(moved.has(Tag::Archive, "/b/doc/part"));
        assert!(moved.has(Tag::Work, "/a/docs"));
        assert!(!moved.has(Tag::Work, "/a/doc"));
    }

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
