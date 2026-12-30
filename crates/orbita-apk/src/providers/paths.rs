//! A path in this document denotes a virtual Android root, never an
//! Orbita path. Even a valid root-path does not authorize an open.
use super::*;

#[derive(Default)]
pub(super) struct Paths(Vec<Rule>);

struct Rule {
    name: String,
    root: String,
    relative: String,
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
        let relative = if raw == "." {
            ""
        } else {
            let s = raw.trim_matches('/');
            if !s.split('/').all(component) {
                return Err(Bad);
            }
            s
        };
        if self
            .0
            .iter()
            .any(|r| r.name == name || (r.root == tag && r.relative == relative))
        {
            return Err(Bad);
        }
        self.0.push(Rule {
            name: name.into(),
            root: tag.into(),
            relative: relative.into(),
        });
        Ok(())
    }
}
