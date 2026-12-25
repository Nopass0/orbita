//! Literal, bounded moves shared by Explorer's worker and the desktop.
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

/// A group of siblings dragged to one directory. The source and target
/// must be normalized absolute paths, with no trailing slash except at root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    from: String,
    to: String,
    names: Vec<String>,
}

fn component(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains('/') && s.trim() == s
        && !s.chars().any(char::is_control)
}

fn directory(s: &str) -> bool {
    s == "/" || s.strip_prefix('/').is_some_and(|p| p.split('/').all(component))
}

fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

impl Move {
    /// Reject malformed names, duplicate entries and moves into descendants.
    /// The filesystem must also check ancestry *after* resolving links.
    pub fn new(from: &str, to: &str, names: Vec<String>) -> Option<Self> {
        if names.is_empty() || names.len() > 256 || !directory(from) || !directory(to) || from == to {
            return None;
        }
        let mut unique = BTreeSet::new();
        let mut bytes = from.len() + to.len() + 8;
        let parent = from.trim_end_matches('/');
        let child = to.strip_prefix(parent).and_then(|s| s.strip_prefix('/')).and_then(|s| s.split('/').next());
        for name in &names {
            bytes += 1 + name.len();
            if !component(name) || !unique.insert(name) || child == Some(name.as_str()) || bytes > super::LIMIT {
                return None;
            }
        }
        Some(Self { from: from.into(), to: to.into(), names })
    }

    /// Encode the complete workspace request.
    pub fn request(&self) -> String { format!("move\n{}\n{}\n{}", self.from, self.to, self.names.join("\n")) }

    /// Decode just the payload of a move request.
    pub fn parse(payload: &str) -> Option<Self> {
        let mut fields = payload.split('\n');
        Self::new(fields.next()?, fields.next()?, fields.take(257).map(String::from).collect())
    }

    /// Original parent.
    pub fn source(&self) -> &str { &self.from }
    /// Destination directory.
    pub fn target(&self) -> &str { &self.to }
    /// Selected names in display order.
    pub fn names(&self) -> &[String] { &self.names }

    /// Follow a path (including a descendant) through this move.
    pub fn relocated(&self, path: &str) -> Option<String> {
        let tail = path.strip_prefix(self.from.trim_end_matches('/'))?.strip_prefix('/')?;
        let name = tail.split('/').next()?;
        self.names.iter().any(|s| s == name).then(|| join(&self.to, tail))
    }

    /// Perform non-replacing renames. On error restore the earlier siblings
    /// in reverse order. A false rollback result requires a fresh listing.
    pub fn apply<E>(&self, mut rename: impl FnMut(&str, &str) -> Result<(), E>) -> Result<(), (E, bool)> {
        for (i, name) in self.names.iter().enumerate() {
            if let Err(error) = rename(&join(&self.from, name), &join(&self.to, name)) {
                let mut restored = true;
                for old in self.names[..i].iter().rev() {
                    restored &= rename(&join(&self.to, old), &join(&self.from, old)).is_ok();
                }
                return Err((error, restored));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_records_and_roll_back_without_overwriting() {
        for bad in ["/\n/a\na", "/a\n/a/b/c\nb", "/a\n/b\n../c", "/a\n/b\nc\nc",
            "/a\n/b\n", "/a//b\n/c\nd", "/.\n/b\na", "a\n/b\nx", "/a\n/b\nx\tz"] {
            assert!(Move::parse(bad).is_none(), "{bad}");
        }
        let plan = Move::parse("/a\n/ab\nb\nтест $a").unwrap();
        assert_eq!(Move::parse(super::super::split(&plan.request()).1), Some(plan.clone()));
        assert_eq!(plan.relocated("/a/b/z").as_deref(), Some("/ab/b/z"));
        assert_eq!(plan.relocated("/a/bc"), None);
        let mut calls = Vec::new();
        assert_eq!(plan.apply(|from, to| {
            calls.push(format!("{from} {to}"));
            if from == "/a/тест $a" { Err(3) } else { Ok(()) }
        }), Err((3, true)));
        assert_eq!(calls, ["/a/b /ab/b", "/a/тест $a /ab/тест $a", "/ab/b /a/b"]);
    }
}
