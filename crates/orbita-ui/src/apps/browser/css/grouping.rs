//! Author rules can contain declarations, nested styles and conditional
//! blocks. Keep source order intact. Limit selector expansion before
//! constructing any large selector lists.
use super::{
    DECLARATIONS, STYLES, Selector, Sheet, layers,
    syntax::{Section, boundary, sections, split},
};
use alloc::{borrow::Cow, format, string::String};

const LIST: usize = 96;
const SELECTOR_BYTES: usize = 512;
const GROUP_BYTES: usize = 16 * 1024;
const EXPANDED_BYTES: usize = 384 * 1024;

#[derive(Default, Clone, Copy)]
struct Scope<'a> {
    parent: Option<&'a str>,
    imports: &'a [super::imports::Entry],
    query: Option<usize>,
    layer: Option<layers::Id>,
    depth: u8,
}

fn keyword<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let prefix = header.get(..name.len())?;
    let rest = &header[name.len()..];
    if prefix.eq_ignore_ascii_case(name)
        && (rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with('('))
    {
        Some(rest.trim())
    } else {
        None
    }
}

fn qualify(parent: &str, mut child: &str) -> Option<String> {
    if parent.len() > SELECTOR_BYTES || child.is_empty() || child.len() > SELECTOR_BYTES {
        return None;
    }
    let mut result = String::new();
    loop {
        let at = boundary(child, |c| c == b'&');
        if at == child.len() {
            if result.is_empty() {
                result.push_str(parent);
                result.push(' ');
            }
            result.push_str(child);
            return (result.len() <= SELECTOR_BYTES).then_some(result);
        }
        if result.len() + at + parent.len() > SELECTOR_BYTES {
            return None;
        }
        result.push_str(&child[..at]);
        result.push_str(parent);
        child = &child[at + 1..];
        if child.starts_with(|c: char| c == '-' || c == '_' || c.is_alphanumeric()) {
            return None;
        }
    }
}

fn nested(parent: &str, head: &str, total: &mut usize) -> Option<String> {
    if *total >= EXPANDED_BYTES || head.len() > GROUP_BYTES {
        return None;
    }
    // Grouped compounds use the specificity of their most specific
    // parent, including a branch which does not itself match this node.
    let grouped = (parent.contains(',') && parent.len() < SELECTOR_BYTES)
        .then(|| format!(":is({parent})"))
        .filter(|s| Selector::parse(s).is_some());
    let parent = grouped.as_deref().unwrap_or(parent);
    let mut list = String::new();
    let mut attempts = 0;
    'outer: for child in split(head, b',').take(LIST) {
        for item in split(parent, b',').take(LIST) {
            attempts += 1;
            if attempts > LIST {
                break 'outer;
            }
            let Some(selector) = qualify(item, child) else {
                continue;
            };
            let added = selector.len() + 1;
            if list.len() + added > GROUP_BYTES || *total + added > EXPANDED_BYTES {
                break 'outer;
            }
            if !list.is_empty() {
                list.push(',');
            }
            *total += added;
            list.push_str(&selector);
        }
    }
    (!list.is_empty()).then_some(list)
}

impl Sheet {
    pub(super) fn compile(
        &mut self,
        source: &str,
        query: Option<usize>,
        imports: &[super::imports::Entry],
    ) {
        self.group(
            source,
            Scope {
                query,
                imports,
                ..Scope::default()
            },
        );
    }

    fn group(&mut self, source: &str, scope: Scope<'_>) {
        if scope.depth > 10 {
            return;
        }
        if let Some(parent) = scope.parent
            && !source.contains('{')
            && !source.contains('@')
        {
            self.publish(parent, source, scope);
            return;
        }
        let child = Scope {
            depth: scope.depth + 1,
            imports: &[],
            ..scope
        };
        for (ordinal, section) in sections(source).enumerate() {
            if self.rules.len() >= STYLES
                || self.declarations.len() >= DECLARATIONS
                || self.presence.as_ref().is_some_and(|p| p.exhausted())
            {
                return;
            }
            let (header, body) = match section {
                Section::Statement(header) => {
                    if keyword(header, "@import").is_some() {
                        if let Some(rule) =
                            scope.imports.iter().find(|entry| entry.ordinal == ordinal)
                        {
                            let mut next = child;
                            if let Some(layer) = &rule.layer {
                                let Some(id) = self.layers.register(scope.layer, layer) else {
                                    continue;
                                };
                                next.layer = Some(id);
                            }
                            if !rule.media.is_empty() {
                                let Some(query) = self.condition(scope.query, &rule.media) else {
                                    continue;
                                };
                                next.query = Some(query);
                            }
                            if let Some(css) = &rule.source {
                                next.imports = &rule.nested;
                                let parent = core::mem::replace(
                                    &mut self.origin,
                                    orbita_web::Address::parse(&rule.url),
                                );
                                self.group(&super::syntax::uncomment(css), next);
                                self.origin = parent;
                            }
                        }
                    } else if let Some(paths) = keyword(header, "@layer") {
                        for name in split(paths, b',').take(128).filter(|s| !s.is_empty()) {
                            self.layers.register(scope.layer, name);
                        }
                    }
                    continue;
                }
                Section::Declarations(body) => {
                    if let Some(parent) = scope.parent {
                        self.publish(parent, body, scope);
                    }
                    continue;
                }
                Section::Rule(header, body) => (header, body),
            };
            if let Some(raw) = keyword(header, "@media") {
                if let Some(query) = self.condition(scope.query, raw) {
                    self.group(
                        body,
                        Scope {
                            query: Some(query),
                            ..child
                        },
                    );
                }
            } else if let Some(name) = keyword(header, "@layer") {
                if let Some(id) = self.layers.register(scope.layer, name) {
                    self.group(
                        body,
                        Scope {
                            layer: Some(id),
                            ..child
                        },
                    );
                }
            } else if let Some(test) = keyword(header, "@supports") {
                if super::conditions::supports(test) {
                    self.group(body, child);
                }
            } else if let Some(name) =
                keyword(header, "@keyframes").or_else(|| keyword(header, "@-webkit-keyframes"))
            {
                if scope.parent.is_none() && !name.is_empty() {
                    self.keyframes(name, body, scope.query);
                }
            } else if !header.starts_with('@') && !header.is_empty() {
                let selectors = if let Some(parent) = scope.parent {
                    let Some(list) = nested(parent, header, &mut self.expanded) else {
                        continue;
                    };
                    Cow::Owned(list)
                } else {
                    Cow::Borrowed(header)
                };
                self.group(
                    body,
                    Scope {
                        parent: Some(&selectors),
                        ..child
                    },
                );
            }
        }
    }

    fn publish(&mut self, selectors: &str, body: &str, scope: Scope<'_>) {
        let mut shared = None;
        for selector in split(selectors, b',').take(LIST) {
            if self.rules.len() >= STYLES {
                return;
            }
            if self.presence.as_mut().is_some_and(|p| p.skip(selector)) {
                continue;
            }
            let Some(selector) = Selector::parse(selector) else {
                continue;
            };
            if self
                .presence
                .as_ref()
                .is_some_and(|p| !p.possible(&selector))
            {
                continue;
            }
            let block = if let Some(index) = shared {
                index
            } else {
                let Some(index) = self.block(body, scope.query) else {
                    return;
                };
                self.blocks[index].layer = scope.layer;
                shared = Some(index);
                index
            };
            self.dynamic |= selector.dynamic;
            self.index[selector.generated]
                .entry(self.scope)
                .or_default()
                .entry(selector.bucket())
                .or_default()
                .push(self.rules.len());
            self.rules.push(super::Rule {
                path_only: selector.path_only(),
                selector,
                block,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::{css::Viewport, dom::Tree};
    use alloc::collections::BTreeMap;

    fn props(doc: &str, id: &str, width: f32) -> BTreeMap<String, String> {
        let t = Tree::parse(doc).unwrap();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        let mut cascade = sheet.resolve(Viewport {
            width,
            ..Viewport::default()
        });
        let i = t
            .nodes
            .iter()
            .position(|n| n.attr("id") == Some(id))
            .unwrap();
        let mut result = BTreeMap::new();
        cascade.apply(&t, i, |k, v| {
            result.insert(k.into(), v.into());
        });
        result
    }

    #[test]
    fn reopened_layers_inline_and_important_use_origin_order_before_selector_weight() {
        let html = r##"
        <style>
            @layer reset, widgets;
            @layer widgets { p { color: red; height:1px!important; display:flex } }
            @layer reset.base { #one { color:blue; margin: 5px!important; display: block } }
        </style>
        <p id="one" style="height: 42px !important">Press</p>
        <style>
            @layer reset {
                #one {color:green; height:3px!important; margin: 8px!important; padding: 10px}
                @layer base { #one { padding: 4px } }
            }
            @layer widgets { p {border-radius:2px} }
            p {display:grid; margin: 1px !important; border-radius:3px}
        </style>"##;
        let actual = props(html, "one", 375.);
        assert_eq!(actual["color"], "red");
        assert_eq!(actual["height"], "42px");
        assert_eq!(actual["display"], "grid");
        assert_eq!(actual["margin"], "5px");
        assert_eq!(actual["padding"], "10px");
        assert_eq!(actual["border-radius"], "3px");
    }

    #[test]
    fn contextual_selectors_and_declarations_before_and_after_groups_follow_source_order() {
        let html = r##"
        <style>
            @layer base {
                .deck, #other {
                    color: red;
                    @media (width < 48rem) {
                        color: blue;
                        > p {margin:4px}
                    }
                    .light & { padding: 7px }
                    &.active {
                        background: black;
                        @supports (display: grid) and (not (color: paint(ink))) {
                            display: grid;
                            & [title="Salt & sea"] { gap: 8px }
                        }
                        background:white
                    }
                    & > .label { color: green }
                }
                .deck .label { color: orange }
            }
        </style>
        <article class=light><section class="deck active" id=one>
            <p class=label id=two title="Salt &amp; sea">Pier</p>
        </section></article>"##;
        let panel = props(html, "one", 390.);
        assert_eq!(panel["color"], "blue");
        assert_eq!(panel["padding"], "7px");
        assert_eq!(panel["background"], "white");
        assert_eq!(panel["display"], "grid");
        let label = props(html, "two", 390.);
        assert_eq!(label["color"], "green");
        assert_eq!(label["gap"], "8px");
        assert_eq!(label["margin"], "4px");
        assert_eq!(props(html, "one", 920.)["color"], "red");
        assert_ne!(props(html, "two", 920.)["margin"], "4px");
    }

    #[test]
    fn nested_work_stops_before_unbounded_cartesian_products() {
        let mut budget = 0;
        let parent = ".a > p, .b > p";
        let children = "& + .item,".repeat(4096);
        assert!(nested(parent, &children, &mut budget).is_none());
        let expanded = nested(parent, "&:hover, & > p", &mut budget).unwrap();
        assert!(expanded.contains(".a > p:hover"));
        assert!(expanded.contains(".b > p > p"));
        assert!(qualify(".a", "&invalid").is_none());
        assert!(nested(parent, "& > p", &mut EXPANDED_BYTES.clone()).is_none());
    }
}
