//! Parse only leading @import rules. Keep each sheet as a separate
//! source. Neither malformed nesting nor a delayed response can change
//! another sheet's rules or its position in the cascade.
use super::{
    conditions::supports,
    syntax::{Section, arg, sections, uncomment, unquote, words},
};
use alloc::{format, string::String, vec::Vec};

#[derive(Default)]
pub(in crate::apps::browser) struct Included {
    pub base: String,
    pub inline: Option<String>,
    pub rules: Vec<Entry>,
}

pub(in crate::apps::browser) struct Entry {
    pub id: u32,
    pub ordinal: usize,
    pub url: String,
    pub layer: Option<String>,
    pub media: String,
    pub source: Option<String>,
    pub nested: Vec<Entry>,
}

fn parse(statement: &str, ordinal: usize) -> Option<Entry> {
    if statement.len() > 3072 {
        return None;
    }
    let mut rest = statement.trim();
    let first = words(rest).next()?;
    let path = if first.starts_with(['\'', '"']) {
        let path = unquote(first);
        if path.len() + 2 != first.len() {
            return None;
        }
        path
    } else {
        unquote(arg(first, "url")?)
    };
    if path.is_empty() || path.len() > 2048 || path.contains(['\\', '\r', '\n', '\0']) {
        return None;
    }
    rest = rest[first.len()..].trim();
    let mut layer = None;
    if let Some(term) = words(rest).next() {
        if term == "layer" {
            layer = Some(String::new());
        } else if let Some(name) = arg(term, "layer") {
            if name.is_empty() || name.len() > 512 {
                return None;
            }
            layer = Some(name.into());
        }
        if layer.is_some() {
            rest = rest[term.len()..].trim();
        }
    }
    if let Some(term) = words(rest).next()
        && let Some(test) = arg(term, "supports")
    {
        if !(supports(test) || supports(&format!("({test})"))) {
            return None;
        }
        rest = rest[term.len()..].trim();
    }
    if rest.len() > 512 {
        return None;
    }
    Some(Entry {
        id: 0,
        ordinal,
        url: path.into(),
        layer,
        media: rest.into(),
        source: None,
        nested: Vec::new(),
    })
}

pub(in crate::apps::browser) fn leading(source: &str) -> Vec<Entry> {
    let mut rules = Vec::new();
    if !source.contains('@') {
        return rules;
    }
    let source = uncomment(source);
    for (ordinal, section) in sections(&source).take(32).enumerate() {
        let Section::Statement(header) = section else {
            break;
        };
        let Some(first) = words(header).next() else {
            break;
        };
        if first.eq_ignore_ascii_case("@import") {
            if let Some(rule) = parse(&header[first.len()..], ordinal) {
                rules.push(rule);
            }
        } else if !(first.eq_ignore_ascii_case("@layer")
            || ordinal == 0 && first.eq_ignore_ascii_case("@charset"))
        {
            break;
        }
    }
    rules
}

impl Entry {
    pub fn current(&self, id: u32, url: &str) -> bool {
        self.id == id && self.source.is_none() && self.url == url
            || self.nested.iter().any(|child| child.current(id, url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_are_ordered_independent_of_byte_offsets_or_completion_and_after_layer_statements() {
        let entries = leading(
            r#"@charset "UTF-8";@layer reset, controls;
            /* ignored */ @import 'base/reset.css' layer(reset);
            @import url("./tint.css") supports(display: masonry);
            @import url(theme/card.css) layer(controls) supports(display: grid) screen and (width >= 20rem);
            a { color: blue }
            @import "late.css";"#,
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].url, "base/reset.css");
        assert_eq!(entries[0].ordinal, 2);
        assert_eq!(entries[1].ordinal, 4);
        assert_eq!(entries[1].layer.as_deref(), Some("controls"));
        assert_eq!(entries[1].media, "screen and (width >= 20rem)");
        assert!(leading(r#"@import "//";"#)[0].source.is_none());
        assert!(leading(r#"@supports (display:grid) { @import "hidden.css"; }"#).is_empty());
        assert!(leading(r#"@import url(escaped\name.css);"#).is_empty());
    }
}
