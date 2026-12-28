//! Right-to-left selectors indexed by their last compound. An invalid pseudo
//! or combinator discards its selector, never broadens it to match all nodes.
mod ordinal;
pub(super) mod presence;
mod relative;

use ordinal::{Order, Ordinal};

use super::{
    Viewport,
    syntax::{boundary, hex_escape, split, unquote},
};
use crate::apps::browser::dom::Tree;
use alloc::{boxed::Box, format, string::String, vec::Vec};

const MAX_PARTS: usize = 16;
const MAX_TESTS: usize = 18;
const MATCH_STEPS: usize = 96;
const HOVER: u8 = 1;
const ACTIVE: u8 = 2;
const FOCUS: u8 = 4;

#[derive(Clone, Copy)]
enum Relation {
    Child,
    Descendant,
    Next,
    Later,
}

enum Test {
    Tag(String),
    Class(String),
    Id(String),
    Attr {
        name: String,
        op: u8,
        value: String,
        insensitive: bool,
    },
    Root,
    Empty,
    First,
    Last,
    Only,
    Link,
    Enabled,
    Disabled,
    Checked,
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Nth(Ordinal),
    Group(Vec<Compound>, bool),
    Has(Vec<Selector>),
}

pub(super) struct Selector {
    parts: Vec<(Compound, Relation)>,
    pub specificity: u32,
    pub dynamic: bool,
    pub generated: usize,
    host: bool,
    slotted: Option<Box<Compound>>,
}

struct Compound {
    tests: Vec<Test>,
    specificity: u32,
    dynamic: u8,
    relative: u8,
}

// The parser already knows when the list ends. A plain class or tag
// would otherwise keep four slots for one compound and four more for
// its one test. Grow normally while more input remains, without a second
// scan or a realloc to trim each finished selector.
fn append<T>(list: &mut Vec<T>, item: T, last: bool) {
    if last {
        list.reserve_exact(1);
    }
    list.push(item);
}

fn named(s: &mut &str) -> Option<String> {
    let mut key = String::new();
    while let Some(c) = s.chars().next() {
        if c == '\\' {
            *s = &s[1..];
            if let Some((digits, span)) = hex_escape(s.as_bytes()) {
                key.push(char::from_u32(u32::from_str_radix(&s[..digits], 16).ok()?)?);
                *s = &s[span..];
            } else {
                let ch = s.chars().next()?;
                key.push(ch);
                *s = &s[ch.len_utf8()..];
            }
        } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
            key.push(c);
            *s = &s[c.len_utf8()..];
        } else {
            break;
        }
    }
    (!key.is_empty()).then_some(key)
}

fn balanced<'a>(s: &mut &'a str, end: u8) -> Option<&'a str> {
    let at = boundary(s, |c| c == end);
    let interior = s[..at].trim();
    *s = s.get(at + 1..)?;
    Some(interior)
}

fn attribute(raw: &str) -> Option<Test> {
    let mut s = raw;
    let name = named(&mut s)?.to_ascii_lowercase();
    s = s.trim_start();
    let op = match s.as_bytes().first() {
        None => 0,
        Some(b'=') => {
            s = &s[1..];
            b'='
        }
        Some(&op @ (b'^' | b'$' | b'~' | b'*' | b'|')) if s.as_bytes().get(1) == Some(&b'=') => {
            s = &s[2..];
            op
        }
        _ => return None,
    };
    let insensitive = s.ends_with(" i") || s.ends_with(" I");
    if insensitive {
        s = &s[..s.len() - 2];
    }
    let value = unquote(s.trim()).into();
    Some(Test::Attr {
        name,
        op,
        value,
        insensitive,
    })
}

impl Compound {
    fn parse(mut s: &str, depth: usize, allow_has: bool) -> Option<Self> {
        if depth > 3 || s.is_empty() {
            return None;
        }
        let mut tests = Vec::new();
        let mut specificity = 0;
        let mut dynamic = 0;
        let mut relative = 0;
        if let Some(next) = s.strip_prefix('*') {
            s = next;
        } else if !s.starts_with(['#', '.', '[', ':']) {
            let mut tag = named(&mut s)?;
            tag.make_ascii_lowercase();
            append(&mut tests, Test::Tag(tag), s.is_empty());
            specificity = 1;
        }
        while !s.is_empty() {
            if tests.len() >= MAX_TESTS {
                return None;
            }
            let ch = *s.as_bytes().first()?;
            s = s.get(1..)?;
            specificity += 1 << 10;
            let test = match ch {
                b'#' => {
                    specificity += (1 << 20) - (1 << 10);
                    Test::Id(named(&mut s)?)
                }
                b'.' => Test::Class(named(&mut s)?),
                b'[' => attribute(balanced(&mut s, b']')?)?,
                b':' => {
                    let name = named(&mut s)?.to_ascii_lowercase();
                    match name.as_str() {
                        "root" => Test::Root,
                        "empty" => Test::Empty,
                        "first-child" => Test::First,
                        "last-child" => Test::Last,
                        "only-child" => Test::Only,
                        "link" | "any-link" => Test::Link,
                        "enabled" => Test::Enabled,
                        "disabled" => Test::Disabled,
                        "checked" => Test::Checked,
                        "hover" => {
                            dynamic |= HOVER;
                            Test::Hover
                        }
                        "active" => {
                            dynamic |= ACTIVE;
                            Test::Active
                        }
                        key @ ("focus" | "focus-visible" | "focus-within") => {
                            dynamic |= FOCUS;
                            match key {
                                "focus-visible" => Test::FocusVisible,
                                "focus-within" => Test::FocusWithin,
                                _ => Test::Focus,
                            }
                        }
                        "first-of-type" => Test::Nth(Ordinal::one(Order::Type)),
                        "last-of-type" => Test::Nth(Ordinal::one(Order::LastType)),
                        "only-of-type" => Test::Nth(Ordinal::one(Order::OnlyType)),
                        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                            let order = match name.as_str() {
                                "nth-child" => Order::Child,
                                "nth-last-child" => Order::LastChild,
                                "nth-of-type" => Order::Type,
                                _ => Order::LastType,
                            };
                            s = s.strip_prefix('(')?;
                            let (ordinal, weight, changes) = Ordinal::parse(
                                order,
                                balanced(&mut s, b')')?,
                                depth + 1,
                                allow_has,
                            )?;
                            specificity += weight;
                            dynamic |= changes;
                            // A change to one sibling can renumber every
                            // other item accepted by an "of" filter.
                            relative |= changes;
                            Test::Nth(ordinal)
                        }
                        "has" if allow_has => {
                            s = s.strip_prefix('(')?;
                            let (branches, weight, changes) =
                                relative::parse(balanced(&mut s, b')')?, depth + 1)?;
                            specificity -= 1 << 10;
                            specificity += weight;
                            dynamic |= changes;
                            relative |= changes;
                            Test::Has(branches)
                        }
                        "where" | "is" | "not" => {
                            s = s.strip_prefix('(')?;
                            let values = balanced(&mut s, b')')?;
                            let mut options = Vec::new();
                            let mut max = 0;
                            for item in split(values, b',') {
                                if options.len() == MAX_TESTS {
                                    return None;
                                }
                                let part = Self::parse(item, depth + 1, allow_has)?;
                                relative |= part.relative;
                                dynamic |= part.dynamic;
                                max = max.max(part.specificity);
                                options.push(part);
                            }
                            if options.is_empty() {
                                return None;
                            }
                            specificity -= 1 << 10;
                            if name != "where" {
                                specificity += max;
                            }
                            Test::Group(options, name == "not")
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            };
            append(&mut tests, test, s.is_empty());
        }
        Some(Self {
            tests,
            specificity,
            dynamic,
            relative,
        })
    }

    fn matches(&self, t: &Tree, i: usize, view: Viewport) -> bool {
        let mut work = relative::Work::new();
        self.test(t, i, view, &mut work) && !work.exhausted()
    }

    fn test(&self, t: &Tree, i: usize, view: Viewport, work: &mut relative::Work) -> bool {
        let n = &t.nodes[i];
        let within = |target: Option<usize>| target.is_some_and(|v| (i..n.end).contains(&v));
        self.tests.iter().all(|test| match test {
            Test::Tag(tag) => &n.tag == tag,
            Test::Class(k) => n.classes().any(|c| c == k),
            Test::Id(k) => n.attr("id") == Some(k.as_str()),
            Test::Attr {
                name,
                op,
                value,
                insensitive,
            } => {
                let Some(raw) = n.attr(name) else {
                    return false;
                };
                if *op == 0 {
                    return true;
                }
                let (lower, v);
                let (s, pat) = if *insensitive {
                    lower = raw.to_ascii_lowercase();
                    v = value.to_ascii_lowercase();
                    (lower.as_str(), v.as_str())
                } else {
                    (raw, value.as_str())
                };
                match op {
                    b'=' => s == pat,
                    b'~' => s.split_ascii_whitespace().any(|v| v == pat),
                    b'|' => s == pat || s.strip_prefix(pat).is_some_and(|s| s.starts_with('-')),
                    b'^' => !pat.is_empty() && s.starts_with(pat),
                    b'$' => !pat.is_empty() && s.ends_with(pat),
                    b'*' => !pat.is_empty() && s.contains(pat),
                    _ => false,
                }
            }
            Test::Root => i == 0,
            Test::Empty => n.end == i + 1 && n.text.is_empty(),
            Test::First => i == 0 || n.position == 1,
            Test::Last => i == 0 || n.position == t.nodes[n.parent].elements,
            Test::Only => i == 0 || (n.position == 1 && t.nodes[n.parent].elements == 1),
            Test::Link => n.tag == "a" && n.has("href"),
            Test::Enabled => {
                matches!(n.tag.as_str(), "input" | "select" | "button" | "textarea")
                    && !n.has("disabled")
            }
            Test::Disabled => n.has("disabled"),
            Test::Checked => n.has("checked") || n.has("selected"),
            Test::Hover => within(view.hover),
            Test::Active => within(view.active),
            Test::FocusWithin => within(view.focus),
            Test::Focus | Test::FocusVisible => {
                let mut target = view.focus.filter(|&j| j < t.nodes.len());
                while let Some(j) = target
                    && t.nodes[j].scope != n.scope
                {
                    if t.nodes[j].scope == 0 {
                        target = None;
                        break;
                    }
                    target = Some(usize::from(t.nodes[j].scope));
                }
                target == Some(i) && (!matches!(test, Test::FocusVisible) || view.focus_visible)
            }
            Test::Nth(ordinal) => ordinal.matches(t, i, view, work),
            Test::Group(options, negative) => {
                options.iter().any(|q| q.test(t, i, view, work)) != *negative
            }
            Test::Has(branches) => relative::matches(branches, t, i, view, work),
        })
    }
}

impl Selector {
    pub fn parse(s: &str) -> Option<Self> {
        Self::parse_at(s, 0, true)
    }

    fn parse_at(s: &str, depth: usize, allow_has: bool) -> Option<Self> {
        if s.len() > 512 {
            return None;
        }
        let mut parts = Vec::new();
        let original = s.trim();
        let mut generated = 0;
        let mut target = original;
        let qualified;
        for (suffix, side) in [
            ("::before", 1),
            ("::after", 2),
            (":before", 1),
            (":after", 2),
        ] {
            let Some(prefix) = original.strip_suffix(suffix) else {
                continue;
            };
            // A terminal pseudo-element implicitly has a universal host
            // after a combinator, including descendant whitespace.
            if prefix.ends_with('\\') {
                return None;
            }
            generated = side;
            if prefix.is_empty()
                || prefix.ends_with(char::is_whitespace)
                || prefix.ends_with(['>', '+', '~'])
            {
                qualified = format!("{prefix}*");
                target = &qualified;
            } else {
                target = prefix
            }
            break;
        }
        let mut specificity = u32::from(generated != 0);
        let mut dynamic = false;
        let mut host = false;
        let slot_prefix;
        let slotted = if let Some((prefix, raw)) = target.rsplit_once("::slotted(") {
            let qualifier = Compound::parse(raw.strip_suffix(')')?.trim(), depth, allow_has)?;
            specificity += 1 + qualifier.specificity;
            dynamic |= qualifier.dynamic != 0;
            target = if prefix.is_empty()
                || prefix.ends_with(char::is_whitespace)
                || prefix.ends_with(['>', '+', '~'])
            {
                slot_prefix = format!("{prefix}*");
                &slot_prefix
            } else {
                prefix
            };
            Some(Box::new(qualifier))
        } else {
            None
        };
        let mut remaining = target;
        let mut relation = Relation::Descendant;
        loop {
            if parts.len() >= MAX_PARTS {
                return None;
            }
            let end = boundary(remaining, |b| {
                b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~')
            });
            let token = &remaining[..end];
            let part = if let Some(rest) = token.strip_prefix(":host") {
                if !parts.is_empty() {
                    return None;
                }
                host = true;
                specificity += 1 << 10;
                if rest.is_empty() {
                    Compound::parse("*", depth, allow_has)?
                } else if let Some(mut argument) = rest.strip_prefix('(') {
                    let filter = balanced(&mut argument, b')')?.trim();
                    if filter.is_empty()
                        || !argument.is_empty() && !argument.starts_with(['.', '#', '[', ':'])
                    {
                        return None;
                    }
                    Compound::parse(&format!("{filter}{argument}"), depth, allow_has)?
                } else if rest.starts_with(['.', '#', '[', ':']) {
                    Compound::parse(rest, depth, allow_has)?
                } else {
                    return None;
                }
            } else {
                Compound::parse(token, depth, allow_has)?
            };
            specificity += part.specificity;
            dynamic |= part.dynamic != 0;
            remaining = remaining[end..].trim_start();
            append(&mut parts, (part, relation), remaining.is_empty());
            let Some(&ch) = remaining.as_bytes().first() else {
                break;
            };
            relation = match ch {
                b'>' => Relation::Child,
                b'+' => Relation::Next,
                b'~' => Relation::Later,
                _ => Relation::Descendant,
            };
            if !matches!(relation, Relation::Descendant) {
                remaining = remaining[1..].trim_start();
            }
        }
        Some(Self {
            parts,
            specificity,
            dynamic,
            generated,
            host,
            slotted,
        })
    }

    // An ancestry path records the state of each node and the attributes
    // the sheet reads. Sibling relationships and arbitrary nth expressions
    // still need the original tree, as do shadow and slot selectors.
    pub fn path_only(&self) -> bool {
        fn plain(c: &Compound) -> bool {
            c.tests.iter().all(|test| match test {
                Test::Nth(..) | Test::Has(..) => false,
                // URLs commonly differ on every repeated card. Recheck the
                // selector instead of keying the entire subtree on the URL.
                Test::Attr { name, op, .. }
                    if *op != 0 && matches!(name.as_str(), "href" | "src" | "action") =>
                {
                    false
                }
                Test::Group(options, _) => options.iter().all(plain),
                _ => true,
            })
        }
        !self.host
            && self.slotted.is_none()
            && self
                .parts
                .iter()
                .all(|(c, r)| matches!(r, Relation::Child | Relation::Descendant) && plain(c))
    }

    pub fn path_attributes<'a>(&'a self, names: &mut alloc::collections::BTreeMap<&'a str, bool>) {
        fn collect<'a>(c: &'a Compound, names: &mut alloc::collections::BTreeMap<&'a str, bool>) {
            for test in &c.tests {
                match test {
                    Test::Attr { name, op, .. } => *names.entry(name).or_default() |= *op != 0,
                    Test::Group(options, _) => {
                        for part in options {
                            collect(part, names)
                        }
                    }
                    _ => {}
                }
            }
        }
        for (c, _) in &self.parts {
            collect(c, names);
        }
    }

    pub fn bucket(&self) -> String {
        let mut class = None;
        let mut tag = None;
        let subject = self
            .slotted
            .as_deref()
            .unwrap_or(&self.parts.last().unwrap().0);
        for test in &subject.tests {
            match test {
                Test::Id(id) => return format!("#{id}"),
                Test::Class(k) => class = Some(k),
                Test::Tag(k) => tag = Some(k),
                _ => {}
            }
        }
        if let Some(class) = class {
            format!(".{class}")
        } else {
            tag.map_or_else(|| "*".into(), String::clone)
        }
    }

    #[cfg(test)]
    pub fn matches(&self, t: &Tree, i: usize, view: Viewport) -> bool {
        self.scoped(t, i, view, 0)
    }

    pub(super) fn needs_shadow(&self) -> bool {
        self.host || self.slotted.is_some()
    }

    /// Ordinary selectors remain within a logical tree. Only an explicit
    /// :host can test the host at its outer edge, and only ::slotted()
    /// can target a projected node from inside.
    pub fn scoped(&self, t: &Tree, i: usize, view: Viewport, scope: u16) -> bool {
        let mut steps = relative::Work::new();
        let anchor = if let Some(filter) = &self.slotted {
            let n = &t.nodes[i];
            if !n.assigned
                || scope == 0
                || t.nodes[n.parent].scope != scope
                || !filter.matches(t, i, view)
            {
                return false;
            }
            n.parent
        } else {
            i
        };
        self.ancestor(t, anchor, self.parts.len() - 1, view, scope, &mut steps)
            && !steps.exhausted()
    }

    fn ancestor(
        &self,
        t: &Tree,
        i: usize,
        part: usize,
        view: Viewport,
        scope: u16,
        steps: &mut relative::Work,
    ) -> bool {
        if part == 0 && self.host {
            if scope == 0 || usize::from(scope) != i {
                return false;
            }
        } else if t.nodes[i].scope != scope {
            return false;
        }
        if !steps.ancestor() {
            return false;
        }
        let (compound, relation) = &self.parts[part];
        if !compound.test(t, i, view, steps) {
            return false;
        }
        if part == 0 {
            return true;
        }
        let mut j = i;
        let mut next = |v| self.ancestor(t, v, part - 1, view, scope, steps);
        match relation {
            Relation::Child => i > 0 && next(t.selector_parent(i)),
            Relation::Next => t.nodes[i].previous.is_some_and(next),
            Relation::Descendant => {
                while j > 0 && j != usize::from(scope) {
                    j = t.selector_parent(j);
                    if next(j) {
                        return true;
                    }
                }
                false
            }
            Relation::Later => {
                for _ in 0..MATCH_STEPS {
                    let Some(k) = t.nodes[j].previous else {
                        break;
                    };
                    if next(k) {
                        return true;
                    }
                    j = k;
                }
                false
            }
        }
    }
}

impl super::Sheet {
    /// Only a target or one of its ancestors can gain or lose a pointer
    /// or focus pseudo-class. If every dynamic compound keeps its truth
    /// value there, the entire selector does too, even across + and ~.
    /// Shadow retargeting and excessive work take the ordinary reflow path.
    pub(in crate::apps::browser) fn interaction_changed(
        &self,
        tree: &Tree,
        old: Viewport,
        next: Viewport,
    ) -> bool {
        let changes = (u8::from(old.hover != next.hover) * HOVER)
            | (u8::from(old.active != next.active) * ACTIVE)
            | (u8::from((old.focus, old.focus_visible) != (next.focus, next.focus_visible))
                * FOCUS);
        if !self.dynamic || changes == 0 {
            return false;
        }

        // Each branch includes its root. Once we reach an already visited
        // node, its ancestors are already in the list as well.
        let mut path = [0u16; 64];
        let mut count = 0;
        for mut i in [
            old.hover,
            next.hover,
            old.active,
            next.active,
            old.focus,
            next.focus,
        ]
        .into_iter()
        .flatten()
        {
            loop {
                let Some(n) = tree.nodes.get(i) else {
                    return true;
                };
                if n.scope != 0 || n.host || n.assigned {
                    return true;
                }
                if path[..count].contains(&(i as u16)) {
                    break;
                }
                if count == path.len() {
                    return true;
                }
                path[count] = i as u16;
                count += 1;
                if i == 0 {
                    break;
                }
                i = n.parent;
            }
        }

        let mut remaining = 8_192;
        for rule in &self.rules {
            let selector = &rule.selector;
            if !selector.dynamic {
                continue;
            }
            let compounds = selector
                .parts
                .iter()
                .map(|(part, _)| part)
                .chain(selector.slotted.as_deref());
            for (index, part) in compounds
                .enumerate()
                .filter(|(_, c)| c.dynamic & changes != 0)
            {
                // A relative selector may change a sibling of an ancestor,
                // e.g. label:has(+ input:focus) after a keyboard traversal.
                if part.relative & changes != 0 || count > remaining {
                    return true;
                }
                remaining -= count;
                for &node in &path[..count] {
                    let i = usize::from(node);
                    if part.matches(tree, i, old) == part.matches(tree, i, next) {
                        continue;
                    }
                    // A final universal predicate like ".grid > :hover"
                    // changes on every pointer move, even outside the grid.
                    // For this exact subject we can verify the entire rule.
                    // Earlier compounds may affect arbitrary descendants.
                    if index == 0
                        || index + 1 != selector.parts.len()
                        || selector.slotted.is_some()
                        || selector.host
                        || remaining < 2 * MATCH_STEPS
                    {
                        return true;
                    }
                    remaining -= 2 * MATCH_STEPS;
                    if selector.scoped(tree, i, old, 0) != selector.scoped(tree, i, next, 0) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_singletons_keep_one_slot_in_compiled_selectors() {
        extern crate std;
        use super::super::Sheet;
        use alloc::collections::BTreeMap;
        use core::mem::size_of;

        // Compare only direct singletons with the previous Vec::push
        // policy on this toolchain. Exclude nested predicates, strings,
        // allocator metadata and the browser's built-in stylesheet.
        fn first_growth<T>(item: T) -> usize {
            let mut list = Vec::new();
            list.push(item);
            list.capacity() * size_of::<T>()
        }
        let css = include_str!(
            "../../../../../../scripts/fixtures/web/vendor/bootstrap-5.3.9/bootstrap.min.css"
        );
        let tree =
            Tree::parse("<link rel=stylesheet href='/theme.css'><button>OK</button>").unwrap();
        let key = tree.nodes.iter().find(|n| n.tag == "link").unwrap().key;
        let sheet = Sheet::load(&tree, &BTreeMap::from([(key, css.into())]), true);
        let (mut compounds, mut tests) = (0usize, 0usize);
        for rule in &sheet.rules[sheet.defaults..] {
            let parts = &rule.selector.parts;
            if parts.len() == 1 {
                assert_eq!(parts.capacity(), 1);
                compounds += 1;
            }
            for (part, _) in parts {
                if part.tests.len() == 1 {
                    assert_eq!(part.tests.capacity(), 1);
                    tests += 1;
                }
            }
        }
        assert!(compounds > 0 && tests > 0);
        let sample = (Compound::parse("*", 0, true).unwrap(), Relation::Child);
        let before = compounds * first_growth(sample) + tests * first_growth(Test::Root);
        let after = compounds * size_of::<(Compound, Relation)>() + tests * size_of::<Test>();
        std::println!(
            "CSS_SINGLETONS compounds={compounds} tests={tests} before={before} after={after}"
        );
        assert!(after < before);
    }

    #[test]
    fn universal_hover_is_local_to_its_container_and_includes_the_ancestor_chain() {
        let t = Tree::parse(
            r#"<style>.rows .cell > :hover {color:orange}
            .toggle + :focus-within {display:none}</style>
            <h1></h1><p></p><main class="rows"><div class="cell">
            <a><b></b><span></span></a><img></div></main>
            <section class="toggle"></section><aside><input></aside>"#,
        )
        .unwrap();
        let sheet = super::super::Sheet::load(&t, &Default::default(), true);
        let find = |tag: &str| t.nodes.iter().position(|node| node.tag == tag);
        let hover = |tag: &str| Viewport {
            hover: find(tag),
            ..Default::default()
        };
        let focus = |tag: &str| Viewport {
            focus: find(tag),
            ..Default::default()
        };
        assert!(!sheet.interaction_changed(&t, hover("h1"), hover("p")));
        assert!(sheet.interaction_changed(&t, hover("p"), hover("b")));
        assert!(!sheet.interaction_changed(&t, hover("b"), hover("span")));
        assert!(sheet.interaction_changed(&t, hover("span"), hover("img")));
        assert!(!sheet.interaction_changed(&t, focus("h1"), focus("p")));
        assert!(sheet.interaction_changed(&t, focus("p"), focus("input")));
    }

    #[test]
    fn unchanged_interaction_never_skips_a_different_match() {
        let t = Tree::parse(
            r#"<style>
        section:hover b {opacity:0.2} button:active + span {width:4rem}
        b:focus-visible ~ i {display:none} :where(.row:focus-within) i {font-size:12px}
        span:not(:hover)::after{content:"!"}
        </style><section class="row"><button><b></b><i></i></button>
        <span></span></section><aside></aside>"#,
        )
        .unwrap();
        let sheet = super::super::Sheet::load(&t, &Default::default(), true);
        let mut views = alloc::vec![Viewport::default()];
        for (i, n) in t.nodes.iter().enumerate() {
            if matches!(n.tag.as_str(), "style" | "#text") {
                continue;
            }
            let v = Viewport::default();
            views.extend([
                Viewport {
                    hover: Some(i),
                    ..v
                },
                Viewport {
                    active: Some(i),
                    ..v
                },
                Viewport {
                    focus: Some(i),
                    ..v
                },
                Viewport {
                    focus: Some(i),
                    focus_visible: true,
                    ..v
                },
            ]);
        }
        let mut reused = 0;
        for &old in &views {
            for &next in &views {
                if old == next || sheet.interaction_changed(&t, old, next) {
                    continue;
                }
                reused += 1;
                for rule in sheet.rules.iter().filter(|r| r.selector.dynamic) {
                    for i in 0..t.nodes.len() {
                        assert_eq!(
                            rule.selector.matches(&t, i, old),
                            rule.selector.matches(&t, i, next)
                        );
                    }
                }
            }
        }
        assert!(reused > views.len());
    }

    #[test]
    fn selectors_cover_ancestry_siblings_attributes_and_user_state() {
        let t =
            Tree::parse("<ul id='list'><li>x<li class='hot mt:4' data-x=RED><b>z</b><li>y</ul>")
                .unwrap();
        let i = t.nodes.iter().position(|n| n.tag == "b").unwrap();
        let view = Viewport {
            hover: Some(i),
            ..Viewport::default()
        };
        for selector in [
            "#list li.hot > b",
            "li + li b",
            "li:nth-child(2n):hover b",
            "ul > :not(.cool)[data-x=red i] b",
            r".mt\:4 b",
            "li:first-child ~ li b",
        ] {
            assert!(
                Selector::parse(selector).unwrap().matches(&t, i, view),
                "{selector}"
            );
        }
        assert!(
            !Selector::parse("ul li:last-child b")
                .unwrap()
                .matches(&t, i, view)
        );
        assert!(Selector::parse("b:unknown").is_none());
        assert_eq!(Selector::parse(":where(#list) b").unwrap().specificity, 1);
    }
}
