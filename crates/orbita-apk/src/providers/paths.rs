//! A path in this document denotes a virtual Android root, never an
//! Orbita path. Even a valid root-path does not authorize an open.
use super::*;

#[derive(Default)]
pub(super) struct Paths(Vec<Rule>);

struct Rule {
    name: String,
    root: String,
    // Preserve the binary XML value for getAttributeValue. Distinct
    // spellings of the same virtual path still conflict at validation.
    raw: String,
}

fn relative(raw: &str) -> &str {
    if raw == "." {
        ""
    } else {
        raw.trim_matches('/')
    }
}

fn component(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

impl Paths {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let mut paths = Self::default();
        xml::walk(bytes, &mut paths)?;
        if paths.0.is_empty() {
            return Err(Bad);
        }
        Ok(paths)
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

impl Visitor for Paths {
    const PLAIN_STRINGS: bool = true;

    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        if depth == 0 && tag == "paths" && attrs.0.is_empty() {
            return Ok(());
        }
        if depth != 1
            || parent != "paths"
            || self.0.len() >= 32
            || attrs.0.len() != 2
            || !matches!(
                tag,
                "root-path"
                    | "files-path"
                    | "cache-path"
                    | "external-path"
                    | "external-files-path"
                    | "external-cache-path"
                    | "external-media-path"
            )
        {
            return Err(Bad);
        }
        let name = attrs.text("name").ok_or(Bad)?;
        let raw = attrs.text("path").ok_or(Bad)?;
        if name.len() > 64 || !component(name) || raw.len() > 256 || raw.contains("//") {
            return Err(Bad);
        }
        let path = relative(raw);
        if raw != "." && !path.split('/').all(component) {
            return Err(Bad);
        }
        if self
            .0
            .iter()
            .any(|r| r.name == name || (r.root == tag && relative(&r.raw) == path))
        {
            return Err(Bad);
        }
        self.0.push(Rule {
            name: name.into(),
            root: tag.into(),
            raw: raw.into(),
        });
        Ok(())
    }
}

// This document accepts only a flat, text-free <paths> tree. Preserve
// source order and Android XmlBlock.Parser's initial START_DOCUMENT event.
// Advancing the cursor borrows the verified rules and never reopens a ZIP.
#[cfg(any(test, feature = "startup-probe"))]
impl Document<'_> {
    pub(crate) fn roots(&self) -> usize {
        self.paths.len()
    }

    pub(crate) fn finished(&self) -> bool {
        self.cursor == 2 * self.roots() + 4
    }

    pub(crate) fn advance(&mut self) -> i32 {
        let last = 2 * self.roots() + 4;
        if self.cursor < last {
            self.cursor += 1;
        }
        match self.cursor {
            1 => 0,                  // START_DOCUMENT
            2 => 2,                  // <paths>
            n if n == last => 1,     // END_DOCUMENT, also on repeated next()
            n if n + 1 == last => 3, // </paths>
            n if n % 2 == 1 => 2,
            _ => 3,
        }
    }

    fn rule(&self) -> Option<&Rule> {
        self.paths.0.get(self.cursor.checked_sub(3)? / 2)
    }

    pub(crate) fn tag(&self) -> Option<&str> {
        if self.cursor == 2 || self.cursor == 2 * self.roots() + 3 {
            Some("paths")
        } else {
            self.rule().map(|r| r.root.as_str())
        }
    }

    // Only unqualified attributes are admitted by the source validator.
    pub(crate) fn attribute(&self, key: &str) -> Option<&str> {
        if self.cursor % 2 == 0 {
            return None;
        }
        let r = self.rule()?;
        match key {
            "name" => Some(&r.name),
            "path" => Some(&r.raw),
            _ => None,
        }
    }
}
