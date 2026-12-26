//! Reject only selectors that require a name missing from the entire DOM.
//! The transient bitset admits false positives. A hit still has to pass
//! the original matcher, including scopes, the cascade and live states.
use super::super::imports;
use super::{Compound, Selector, Test, Tree};
use crate::ui::{id, id2};
use alloc::{collections::BTreeMap, string::String, vec, vec::Vec};

const THRESHOLD: usize = 512 * 1024;
const MAX_TESTED: usize = 131_072;
const TAG: u8 = b'<';
const ATTR: u8 = b'[';
const CLASS: u8 = b'.';
const ID: u8 = b'#';

pub(in crate::apps::browser::css) struct Presence {
    bits: Vec<u64>,
    left: usize,
}

fn namespaced(kind: u8, name: &str) -> [u16; 2] {
    let hash = id2(id(name), kind as u64);
    [hash as u16, (hash >> 32) as u16]
}

fn imported(rules: &[imports::Entry]) -> usize {
    rules
        .iter()
        .map(|rule| rule.source.as_ref().map_or(0, String::len) + imported(&rule.nested))
        .sum()
}

impl Presence {
    pub(in crate::apps::browser::css) fn large(
        tree: &Tree,
        external: &BTreeMap<u32, String>,
        imports: &BTreeMap<u32, imports::Included>,
    ) -> Option<Self> {
        let bytes = external.values().map(String::len).sum::<usize>()
            + imports.values().map(|r| imported(&r.rules)).sum::<usize>();
        if bytes <= THRESHOLD {
            return None;
        }
        let mut data = Self {
            bits: vec![0; 1024],
            left: MAX_TESTED,
        };
        for n in &tree.nodes {
            data.insert(TAG, &n.tag);
            for (name, value) in &n.attrs {
                data.insert(ATTR, name);
                if name == "id" {
                    data.insert(ID, value);
                } else if name == "class" {
                    for class in value.split_ascii_whitespace() {
                        data.insert(CLASS, class);
                    }
                }
            }
        }
        Some(data)
    }

    fn insert(&mut self, kind: u8, name: &str) {
        for bit in namespaced(kind, name) {
            self.bits[usize::from(bit / 64)] |= 1u64 << (bit % 64);
        }
    }

    fn contains(&self, kind: u8, name: &str) -> bool {
        namespaced(kind, name)
            .into_iter()
            .all(|bit| self.bits[usize::from(bit / 64)] & (1u64 << (bit % 64)) != 0)
    }

    pub(in crate::apps::browser::css) fn exhausted(&self) -> bool {
        self.left == 0
    }

    // A leading class or ID can often be checked without allocating any
    // selector objects. Leave escapes and ambiguous names to the parser.
    pub(in crate::apps::browser::css) fn skip(&mut self, raw: &str) -> bool {
        if self.left == 0 {
            return true;
        }
        self.left -= 1;
        let Some((&kind, tail)) = raw.as_bytes().split_first() else {
            return false;
        };
        if !matches!(kind, ID | CLASS) {
            return false;
        }
        let n = tail
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count();
        if n == 0 || tail.get(n).is_some_and(|b| *b == b'\\' || !b.is_ascii()) {
            return false;
        }
        !self.contains(kind, &raw[1..n + 1])
    }

    fn compound(&self, part: &Compound) -> bool {
        part.tests.iter().all(|test| match test {
            Test::Tag(tag) => self.contains(TAG, tag),
            Test::Class(class) => self.contains(CLASS, class),
            Test::Id(name) => self.contains(ID, name),
            Test::Attr { name, .. } => self.contains(ATTR, name),
            Test::Group(options, false) => options.iter().any(|o| self.compound(o)),
            Test::Has(options) => options.iter().any(|o| self.possible(o)),
            // Negated tests, ordinals and state may be satisfied at run time.
            _ => true,
        })
    }

    pub(in crate::apps::browser::css) fn possible(&self, selector: &Selector) -> bool {
        selector.parts.iter().all(|(part, _)| self.compound(part))
            && selector
                .slotted
                .as_deref()
                .is_none_or(|part| self.compound(part))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::css::Viewport;

    #[test]
    fn every_real_match_survives_escaped_names_negation_relatives_and_state() {
        let tree = Tree::parse(
            r#"<main id="wrap"><p class="aЖ row:open b" aria-label="Now">Hi</p></main>"#,
        )
        .unwrap();
        let i = tree.nodes.iter().position(|n| n.tag == "p").unwrap();
        let view = Viewport {
            hover: Some(i),
            focus: Some(i),
            ..Default::default()
        };
        assert!(Presence::large(&tree, &BTreeMap::new(), &BTreeMap::new()).is_none());
        let external = BTreeMap::from([(0, " ".repeat(THRESHOLD + 1))]);
        let mut filter = Presence::large(&tree, &external, &BTreeMap::new()).unwrap();
        for raw in [
            ".aЖ",
            r".row\:open",
            r"#\77 rap",
            "#\\77\trap",
            "#\\000077\r\nrap",
            "p:hover",
            "#wrap:focus-within",
            "[aria-label]",
            ".b:not(.absent)",
            "main:has(> p)",
            ":is(.absent,.b)",
            "main > p:where([missing],.b)",
            "p::after",
        ] {
            let selector = Selector::parse(raw).unwrap_or_else(|| panic!("{raw}"));
            assert!(
                (0..tree.nodes.len()).any(|i| selector.matches(&tree, i, view)),
                "{raw}"
            );
            assert!(!filter.skip(raw) && filter.possible(&selector), "{raw}");
        }
        assert!(filter.skip(".absent button"));
        assert!(!filter.possible(&Selector::parse("main [missing]").unwrap()));
        filter.left = 1;
        assert!(!filter.skip("p"));
        assert!(filter.exhausted() && filter.skip("p"));
    }
}
