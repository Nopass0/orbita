//! Reuse selector decisions for repeated markup in a single cascade.
//! A key covers every selector-visible attribute and state in its ancestry.
//! Never cache the computed style. Variables and inheritance still see
//! the actual node. The index is discarded at the end of each layout.
use super::{STYLES, Sheet, Tree, Viewport};
use alloc::{collections::BTreeMap, vec::Vec};

const MAX_PATHS: usize = 1024;
const MAX_CANDIDATES: usize = 16_384;
const UNINDEXED: u16 = u16::MAX;
const MATCH: u16 = 1 << 14;
const SKIP: u16 = 1 << 15;
const _: () = assert!(STYLES < MATCH as usize && MAX_CANDIDATES < u16::MAX as usize);

/// Preserve candidate order and account for rejected selectors against
/// exactly the same per-document work budget on a cache hit.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Candidate(u16);

impl Candidate {
    pub fn new(index: usize) -> Self {
        Self(index as u16)
    }
    pub fn index(self) -> usize {
        usize::from(self.0 & !(MATCH | SKIP))
    }
    pub fn matched(self) -> bool {
        self.0 & MATCH != 0
    }
    pub fn skip(self) -> bool {
        self.0 & SKIP != 0
    }
    pub fn remember(&mut self, matched: bool) {
        self.0 |= if matched { MATCH } else { SKIP };
    }
}

#[derive(Default)]
pub(super) struct Paths {
    path: Vec<u16>,
    plans: Vec<[Option<(u16, u16, u16)>; 3]>,
    repeated: Vec<bool>,
    pool: Vec<Candidate>,
}

impl Paths {
    pub fn index(tree: &Tree, sheet: &Sheet, view: Viewport) -> Self {
        let mut names = BTreeMap::new();
        for rule in &sheet.rules {
            if rule.path_only {
                rule.selector.path_attributes(&mut names);
            }
        }
        let mut shapes = BTreeMap::new();
        let mut path: Vec<u16> = Vec::with_capacity(tree.nodes.len());
        let mut plans = Vec::new();
        let mut repeated = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            let parent = if i == 0 { 0 } else { path[node.parent] };
            let class = node.get("class");
            let id = node.get("id");
            if parent == UNINDEXED
                || node.scope != 0
                || node.host
                || node.assigned
                || node.tag == "#text"
                || node.tag.len() + class.len() + id.len() > 512
            {
                path.push(UNINDEXED);
                continue;
            }
            let attrs = node
                .attrs
                .iter()
                .filter_map(|(k, v)| {
                    names
                        .get(k.as_str())
                        .map(|&value| (k.as_str(), if value { v.as_str() } else { "" }))
                })
                .collect::<Vec<_>>();
            if attrs.len() > 8 || attrs.iter().any(|(k, v)| k.len() + v.len() > 256) {
                path.push(UNINDEXED);
                continue;
            }
            let within = |target: Option<usize>| target.is_some_and(|j| (i..node.end).contains(&j));
            let state = (node.position == 1) as u16
                | ((node.position == tree.nodes[node.parent].elements) as u16) << 1
                | ((node.end == i + 1 && node.text.is_empty()) as u16) << 2
                | ((node.has("disabled") as u16) << 3)
                | (((node.has("checked") || node.has("selected")) as u16) << 4)
                | ((node.has("href") as u16) << 5)
                | ((within(view.hover) as u16) << 6)
                | ((within(view.active) as u16) << 7)
                | ((within(view.focus) as u16) << 8)
                | (((view.focus == Some(i)) as u16) << 9);
            let key = (parent, node.tag.as_str(), id, class, state, attrs);
            let value = if let Some(&id) = shapes.get(&key) {
                repeated[id as usize - 1] = true;
                id
            } else if plans.len() < MAX_PATHS {
                plans.push([None; 3]);
                repeated.push(false);
                let id = plans.len() as u16;
                shapes.insert(key, id);
                id
            } else {
                UNINDEXED
            };
            path.push(value);
        }
        Self {
            path,
            plans,
            repeated,
            pool: Vec::new(),
        }
    }

    fn slot(&self, index: usize) -> Option<usize> {
        let key = *self.path.get(index)?;
        (key != UNINDEXED).then_some(usize::from(key) - 1)
    }
    pub fn lookup(
        &self,
        index: usize,
        side: usize,
        out: &mut Vec<Candidate>,
        budget: &mut usize,
    ) -> bool {
        // Near the work limit the exact position of every rejected selector
        // matters. Use the direct walker for the final partial element.
        if *budget < super::CANDIDATES + 1024 {
            return false;
        }
        let Some((start, end, skipped)) = self.slot(index).and_then(|s| self.plans[s][side]) else {
            return false;
        };
        *budget -= usize::from(skipped);
        out.extend_from_slice(&self.pool[usize::from(start)..usize::from(end)]);
        true
    }
    pub fn store(&mut self, index: usize, side: usize, entries: &[Candidate]) {
        let Some(s) = self.slot(index) else { return };
        if !self.repeated[s] {
            return;
        }
        let start = self.pool.len();
        if start + entries.len() > MAX_CANDIDATES {
            return;
        }
        self.pool
            .extend(entries.iter().copied().filter(|e| !e.skip()));
        let end = self.pool.len();
        let skipped = entries.len() - (end - start);
        self.plans[s][side] = Some((start as u16, end as u16, skipped as u16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    // Compare declaration order as well as values. Later declarations may
    // depend on earlier ones, e.g. em lengths and font-size.
    fn stream(
        tree: &Tree,
        sheet: &Sheet,
        view: Viewport,
        limit: usize,
        cached: bool,
    ) -> (Vec<(usize, usize, String, String)>, usize) {
        let mut css = sheet.resolve(view);
        css.budget = limit;
        if cached {
            css.paths = Paths::index(tree, sheet, view);
        }
        let mut frames = Vec::<(usize, usize)>::new();
        let mut result = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            while frames.last().is_some_and(|&(end, _)| end <= i) {
                css.pop(frames.pop().unwrap().1);
            }
            if node.tag == "#text" {
                continue;
            }
            for side in 0..3 {
                let depth = css.matching(tree, i, side, |key, value| {
                    result.push((i, side, key.into(), value.into()))
                });
                if side == 0 {
                    frames.push((node.end, depth));
                } else {
                    css.pop(depth);
                }
            }
        }
        (result, css.budget)
    }

    #[test]
    fn repeated_paths_recheck_state_siblings_attributes_variables_and_inline() {
        let t = Tree::parse(
            r#"<style>
        .dark > p.x {--tone: black; font-size:18px} .light p.x{--tone:white}
        p:first-child { padding:1px } [open] { color:purple } p:nth-child(2){color:green}
        p:last-child > b::before { content:"end" } [open] + p {padding-left:2px}
        .dark :is(p,a).x b {background:var(--tone)} p:not([open]) b {color:orange}
        p:hover b::after {content:"hover"} p:focus-within {color:gold}
        p.x b:empty {margin:0} [title=x]~p.x b {color:linen!important}
        @media(max-width:600px){p.x::before{content:"phone"}}
        </style><div class="dark"><p class=x title=x open><b>One</b></p><p class=x><b></b></p>
        <p class=x style="--tone:tan"><b>Three</b></p>
        <p class=x><b>Same path</b></p>
        <p class=x><b>Last</b></p></div>
        <div class="light"><p class=x><b>Four</b></p><p class=x open><b>Five</b></p></div>"#,
        )
        .unwrap();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        let children = t
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.tag == "b")
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let paths = Paths::index(&t, &sheet, Viewport::default());
        assert_ne!(paths.slot(children[0]), paths.slot(children[1]));
        assert_eq!(paths.slot(children[2]), paths.slot(children[3]));
        assert_ne!(paths.slot(children[2]), paths.slot(children[5]));
        for width in [390., 1100.] {
            let view = Viewport {
                width,
                hover: Some(children[1]),
                focus: Some(children[6]),
                ..Viewport::default()
            };
            for limit in [100, 180, 231, 500, 1_600, 1_000_000] {
                assert_eq!(
                    stream(&t, &sheet, view, limit, true),
                    stream(&t, &sheet, view, limit, false)
                );
            }
        }
    }

    #[test]
    fn shadow_rules_do_not_leak_and_values_resolve_in_cascade_order() {
        let tree = Tree::parse(
            r#"<style>
        :host,slot::slotted(p),:host p { color:tomato }
        p { padding:1em; font-size:var(--size); --size:12px; color:var(--tone, teal) }
        p::after { color:orange; --lost:1px }
        p::before { content:var(--quote,'start'); font-size:inherit }
        </style><main><i></i>
        <p>one</p><p style="--tone:purple;--size:16px">two</p><p>three</p>
        <i></i></main>"#,
        )
        .unwrap();
        let sheet = Sheet::load(&tree, &BTreeMap::new(), true);
        let view = Viewport::default();
        let (events, budget) = stream(&tree, &sheet, view, 1_000_000, true);
        assert_eq!(
            stream(&tree, &sheet, view, 1_000_000, false),
            (events.clone(), budget)
        );
        for (i, node) in tree.nodes.iter().enumerate().filter(|(_, n)| n.tag == "p") {
            let props = events
                .iter()
                .filter(|(at, side, _, _)| *at == i && *side == 0)
                .map(|(_, _, k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>();
            let styled = node.has("style");
            let expected_size = if styled { "16px" } else { "12px" };
            let expected_color = if styled { "purple" } else { "teal" };
            let font = props
                .iter()
                .position(|&entry| entry == ("font-size", expected_size))
                .unwrap();
            let padding = props
                .iter()
                .position(|&entry| entry == ("padding", "1em"))
                .unwrap();
            assert!(font < padding);
            assert!(props.contains(&("color", expected_color)));
            assert!(!props.contains(&("color", "tomato")));
            assert!(events.iter().any(|(at, side, name, value)| *at == i
                && *side == 1
                && name == "content"
                && value == "'start'"));
            assert!(!events.iter().any(|(at, side, _, _)| *at == i && *side == 2));
        }
    }

    #[test]
    fn unique_links_reuse_paths_but_still_recheck_url_and_siblings() {
        let t = Tree::parse(
            r#"<style>
            a[href] b {color:teal} a[href^="mailto:"] b {color:purple}
            a:nth-child(even) b::before {content:"even"}
            a[title="first"] + a b {padding-left:20px}
            </style><main><span></span>
            <a href="/1" title="first"><b>First</b></a>
            <a href="/2"><b>Second</b></a>
            <a href="mailto:test@example.test"><b>Third</b></a>
            <a href="/4"><b>Fourth</b></a><span></span></main>"#,
        )
        .unwrap();
        let view = Viewport::default();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        let paths = Paths::index(&t, &sheet, view);
        let children = t
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (n.tag == "b").then_some(i))
            .collect::<Vec<_>>();
        let key = paths.slot(children[0]).unwrap();
        assert!(children.iter().all(|&i| paths.slot(i) == Some(key)));
        let (emitted, left) = stream(&t, &sheet, view, 1_000_000, true);
        let (normal, right) = stream(&t, &sheet, view, 1_000_000, false);
        assert_eq!(left, right);
        assert_eq!(emitted, normal);
        assert_eq!(
            emitted
                .iter()
                .filter(|(_, _, _, v)| v == "purple")
                .map(|v| v.0)
                .collect::<Vec<_>>(),
            [children[2]]
        );
        assert_eq!(
            emitted
                .iter()
                .filter(|(_, _, k, _)| k == "padding-left")
                .map(|v| v.0)
                .collect::<Vec<_>>(),
            [children[1]]
        );
    }

    #[test]
    fn path_limit_and_unindexed_ancestors_fall_back_to_direct_matching() {
        use alloc::format;
        let mut html = String::from("<style>div span{color:teal}</style>");
        for i in 0..MAX_PATHS + 12 {
            html.push_str(&format!("<div id='d{i}'><span>x</span></div>"));
        }
        let t = Tree::parse(&html).unwrap();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        let paths = Paths::index(&t, &sheet, Viewport::default());
        assert_eq!(paths.plans.len(), MAX_PATHS);
        assert!(paths.slot(t.nodes.len() - 2).is_none());
        let view = Viewport::default();
        assert_eq!(
            stream(&t, &sheet, view, 1_000_000, true),
            stream(&t, &sheet, view, 1_000_000, false)
        );
    }
}
