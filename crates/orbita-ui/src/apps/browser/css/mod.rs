//! Retained author stylesheets, indexed selectors, cascading and computed
//! styles. The browser profile can turn author styles off at any time.
//! No rules from these documents enter the trusted Orbita design loader.
pub(super) mod animation;
mod computed;
mod curve;
mod grid;
mod selector;
mod syntax;
mod values;

pub(super) use computed::{Computed, Decoration, Ink, Placement};
pub(super) use values::Units;

use super::dom::Tree;
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use selector::Selector;
use syntax::{boundary, pairs, split, uncomment};

const STYLES: usize = 4_096;
const DECLARATIONS: usize = 32_768;
const CANDIDATES: usize = 512;
const VARIABLES: usize = 512;
const VALUE: usize = 4_096;
const INLINE: u32 = 1 << 30;
const IMPORTANT: u32 = 1 << 31;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Viewport {
    pub width: f32,
    pub height: f32,
    pub ratio: f32,
    pub dark: bool,
    pub coarse: bool,
    pub reduced_motion: bool,
    pub hover: Option<usize>,
    pub active: Option<usize>,
    pub focus: Option<usize>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 1024.,
            height: 768.,
            ratio: 1.,
            dark: false,
            coarse: false,
            reduced_motion: false,
            hover: None,
            active: None,
            focus: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Sheet {
    pub dynamic: bool,
    pub responsive: bool,
    rules: Vec<Rule>,
    frames: Vec<animation::Definition>,
    defaults: usize,
    declarations: Vec<Declaration>,
    blocks: Vec<Block>,
    media: Vec<Condition>,
    index: BTreeMap<String, Vec<usize>>,
    inline: BTreeMap<usize, usize>,
}

struct Rule {
    selector: Selector,
    block: usize,
}

struct Block {
    query: Option<usize>,
    start: usize,
    end: usize,
}

struct Declaration {
    name: String,
    value: String,
    important: bool,
}

struct Condition {
    parent: Option<usize>,
    query: String,
}

fn pixels(raw: &str) -> Option<f32> {
    let v = raw.trim();
    let (n, multiplier) = if let Some(n) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) {
        (n, 16.)
    } else {
        (v.strip_suffix("px").unwrap_or(v), 1.)
    };
    n.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|n| n * multiplier)
}

fn resolution(raw: &str) -> Option<f32> {
    let v = raw.trim();
    if let Some(dpi) = v.strip_suffix("dpi") {
        return values::number(dpi).map(|v| v / 96.);
    }
    if let Some(dpcm) = v.strip_suffix("dpcm") {
        return values::number(dpcm).map(|v| v * 2.54 / 96.);
    }
    values::number(v.strip_suffix("dppx").or_else(|| v.strip_suffix('x'))?)
}

/// An image's source size uses the first matching media condition, and
/// resolves viewport units as CSS pixels before applying the pixel ratio.
pub(super) fn image_size(raw: &str, view: Viewport, width: &str) -> f32 {
    let u = Units {
        view,
        em: 16.,
        root: 16.,
    };
    if raw.len() <= 4096 {
        for entry in split(raw, b',').take(24) {
            let Some(length) = syntax::words(entry).last() else {
                continue;
            };
            let query = entry[..entry.len() - length.len()].trim();
            if !query.is_empty() && !media(&query.to_ascii_lowercase(), view) {
                continue;
            }
            let n = if length == "auto" {
                values::number(width)
            } else if length.contains('%') {
                None
            } else {
                u.pixels(length)
            };
            if let Some(n) = n.filter(|n| *n > 0.) {
                return n;
            }
        }
    }
    view.width.max(1.)
}

pub(super) fn media(query: &str, view: Viewport) -> bool {
    split(query, b',').any(|query| {
        let negate = query.starts_with("not ");
        let q = query.trim_start_matches("not ").trim_start_matches("only ");
        let ok = q.split(" and ").all(|feature| {
            let f = feature.trim();
            if matches!(f, "screen" | "all" | "") {
                return true;
            }
            let f = f.strip_prefix('(').unwrap_or(f);
            let f = f.strip_suffix(')').unwrap_or(f).trim();
            let Some((key, value)) = f.split_once(':') else {
                if let Some((key, value)) = f.split_once(">=") {
                    return key.trim() == "width" && pixels(value).is_some_and(|n| view.width >= n);
                }
                if let Some((key, value)) = f.split_once("<=") {
                    return key.trim() == "width" && pixels(value).is_some_and(|n| view.width <= n);
                }
                return false;
            };
            let v = value.trim();
            match key.trim() {
                "min-width" | "min-device-width" => pixels(v).is_some_and(|n| view.width >= n),
                "max-width" | "max-device-width" => pixels(v).is_some_and(|n| view.width <= n),
                "min-height" => pixels(v).is_some_and(|n| view.height >= n),
                "width" => pixels(v).is_some_and(|n| view.width == n),
                "height" => pixels(v).is_some_and(|n| view.height == n),
                "resolution" => resolution(v).is_some_and(|n| (view.ratio - n).abs() < 0.001),
                "min-resolution" => resolution(v).is_some_and(|n| view.ratio >= n),
                "max-resolution" => resolution(v).is_some_and(|n| view.ratio <= n),
                "-webkit-min-device-pixel-ratio" => {
                    values::number(v).is_some_and(|n| view.ratio >= n)
                }
                "-webkit-max-device-pixel-ratio" => {
                    values::number(v).is_some_and(|n| view.ratio <= n)
                }
                "max-height" => pixels(v).is_some_and(|n| view.height <= n),
                "orientation" => {
                    v == if view.width > view.height {
                        "landscape"
                    } else {
                        "portrait"
                    }
                }
                "prefers-color-scheme" => v == if view.dark { "dark" } else { "light" },
                "prefers-reduced-motion" => {
                    v == if view.reduced_motion {
                        "reduce"
                    } else {
                        "no-preference"
                    }
                }
                "pointer" | "any-pointer" => v == if view.coarse { "coarse" } else { "fine" },
                "hover" | "any-hover" => v == if view.coarse { "none" } else { "hover" },
                _ => false,
            }
        });
        negate != ok
    })
}

impl Sheet {
    pub fn load(tree: &Tree, external: &BTreeMap<u32, String>, enabled: bool) -> Self {
        let mut sheet = Self::default();
        sheet.compile(
            include_str!("../../../../../../assets/apps/browser/v1/content.css"),
            None,
            0,
        );
        sheet.defaults = sheet.rules.len();
        if !enabled {
            return sheet;
        }
        for n in &tree.nodes {
            let source = match n.tag.as_str() {
                "style" if !n.has("disabled") => &n.text,
                "link" if !n.has("disabled") => {
                    let Some(s) = external.get(&n.key) else {
                        continue;
                    };
                    s
                }
                _ => continue,
            };
            let query = n
                .attr("media")
                .filter(|s| !s.is_empty())
                .and_then(|v| sheet.condition(None, v));
            sheet.compile(&uncomment(source), query, 0);
        }
        for (i, n) in tree.nodes.iter().enumerate() {
            if let Some(inline) = n.attr("style")
                && let Some(block) = sheet.block(&uncomment(inline), None)
            {
                sheet.inline.insert(i, block);
            }
        }
        sheet
    }

    fn condition(&mut self, parent: Option<usize>, raw: &str) -> Option<usize> {
        if raw.len() > 512 || self.media.len() >= STYLES {
            return None;
        }
        self.responsive = true;
        self.media.push(Condition {
            parent,
            query: raw.trim().to_ascii_lowercase(),
        });
        Some(self.media.len() - 1)
    }

    fn compile(&mut self, source: &str, condition: Option<usize>, depth: u8) {
        if depth > 6 {
            return;
        }
        for (header, body) in pairs(source) {
            if self.rules.len() >= STYLES || self.declarations.len() >= DECLARATIONS {
                return;
            }
            if let Some(q) = header.strip_prefix("@media") {
                if let Some(condition) = self.condition(condition, q) {
                    self.compile(body, Some(condition), depth + 1);
                }
                continue;
            }
            if header.starts_with("@layer")
                || header.starts_with("@supports") && !header.contains(" not ")
            {
                self.compile(body, condition, depth + 1);
                continue;
            }
            if let Some(name) = header
                .strip_prefix("@keyframes")
                .or_else(|| header.strip_prefix("@-webkit-keyframes"))
            {
                if name.starts_with(char::is_whitespace) {
                    self.keyframes(name, body, condition);
                }
                continue;
            }
            if header.starts_with('@') {
                continue;
            }
            let Some(block) = self.block(body, condition) else {
                continue;
            };
            for v in split(header, b',').take(96) {
                if self.rules.len() >= STYLES {
                    return;
                }
                let Some(selector) = Selector::parse(v) else {
                    continue;
                };
                self.dynamic |= selector.dynamic;
                self.index
                    .entry(selector.bucket())
                    .or_default()
                    .push(self.rules.len());
                self.rules.push(Rule { selector, block });
            }
        }
    }

    fn block(&mut self, body: &str, query: Option<usize>) -> Option<usize> {
        let start = self.declarations.len();
        for decl in split(body, b';').take(128) {
            if self.declarations.len() >= DECLARATIONS {
                break;
            }
            let Some((name, value)) = decl.split_once(':') else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() || name.len() > 120 || value.len() > VALUE {
                continue;
            }
            let name = if name.starts_with("--") {
                name.into()
            } else {
                name.to_ascii_lowercase()
            };
            let mut value = value.trim();
            let important = if let Some((prefix, suffix)) = value.rsplit_once('!')
                && suffix.trim().eq_ignore_ascii_case("important")
            {
                value = prefix.trim_end();
                true
            } else {
                false
            };
            if value.is_empty() {
                continue;
            }
            self.responsive |= ["vw", "vh", "vmin", "vmax", "auto-fit", "auto-fill"]
                .iter()
                .any(|p| value.contains(p));
            self.declarations.push(Declaration {
                name,
                value: value.into(),
                important,
            });
        }
        let end = self.declarations.len();
        if end == start {
            return None;
        }
        self.blocks.push(Block { query, start, end });
        Some(self.blocks.len() - 1)
    }

    pub fn resolve(&self, view: Viewport) -> Cascade<'_> {
        let mut matches = Vec::with_capacity(self.media.len());
        for c in &self.media {
            let applies = c.parent.is_none_or(|p| matches[p]) && media(&c.query, view);
            matches.push(applies);
        }
        Cascade {
            sheet: self,
            view,
            matches,
            vars: Vec::new(),
            declarations: Vec::new(),
            candidates: Vec::new(),
            budget: 1_000_000,
            animated: 0,
        }
    }
}

/// Variables are scoped by the linear walk of the tree. Descending a node
/// adds only its own declarations, leaving the parent's dictionary shared.
pub(super) struct Cascade<'a> {
    sheet: &'a Sheet,
    view: Viewport,
    matches: Vec<bool>,
    vars: Vec<(&'a str, &'a str)>,
    declarations: Vec<(u32, usize)>,
    candidates: Vec<usize>,
    budget: usize,
    animated: usize,
}

impl<'a> Cascade<'a> {
    pub fn pop(&mut self, depth: usize) {
        self.vars.truncate(depth);
    }
    fn gather(&mut self, key: &str) {
        if let Some(entries) = self.sheet.index.get(key) {
            let room = CANDIDATES.saturating_sub(self.candidates.len());
            self.candidates.extend(entries.iter().copied().take(room));
        }
    }
    fn include(&mut self, id: usize, priority: u32) {
        let block = &self.sheet.blocks[id];
        for idx in block.start..block.end {
            if self.declarations.len() >= 1024 || self.budget == 0 {
                break;
            }
            self.budget -= 1;
            let decl = &self.sheet.declarations[idx];
            self.declarations
                .push((priority | if decl.important { IMPORTANT } else { 0 }, idx));
        }
    }

    /// Resolve normal and important declarations using specificity then
    /// source order. Do not decode CSS again on a pointer move or resize.
    pub fn apply(&mut self, t: &Tree, i: usize, mut emit: impl FnMut(&str, &str)) -> usize {
        let start = self.vars.len();
        if self.budget == 0 {
            return start;
        }
        let n = &t.nodes[i];
        self.declarations.clear();
        self.candidates.clear();
        if !self.sheet.rules.is_empty() {
            if let Some(id) = n.attr("id").filter(|s| s.len() <= 512) {
                self.gather(&format!("#{id}"));
            }
            for class in n.classes().take(60).filter(|s| s.len() <= 512) {
                self.gather(&format!(".{class}"));
            }
            self.gather(&n.tag);
            self.gather("*");
            self.candidates.sort_unstable();
            self.candidates.dedup();
            let mut best: Option<(usize, u32)> = None;
            for pos in 0..self.candidates.len() {
                if self.budget == 0 {
                    break;
                }
                self.budget -= 1;
                let rule = &self.sheet.rules[self.candidates[pos]];
                if !self.sheet.blocks[rule.block]
                    .query
                    .is_none_or(|q| self.matches[q])
                {
                    continue;
                }
                if !rule.selector.matches(t, i, self.view) {
                    continue;
                }
                let author = self.candidates[pos] >= self.sheet.defaults;
                let spec = rule.selector.specificity + if author { 1 << 29 } else { 0 };
                if let Some((id, last)) = best {
                    if id == rule.block {
                        best = Some((id, spec.max(last)));
                        continue;
                    }
                    self.include(id, last);
                }
                best = Some((rule.block, spec));
            }
            if let Some((id, spec)) = best {
                self.include(id, spec);
            }
        }
        if let Some(&id) = self.sheet.inline.get(&i) {
            self.include(id, INLINE);
        }
        self.declarations.sort_unstable();
        for &(_, id) in &self.declarations {
            let decl = &self.sheet.declarations[id];
            if decl.name.starts_with("--") && self.vars.len() < VARIABLES {
                self.vars.push((&decl.name, &decl.value));
            }
        }
        // Lengths expressed in em use the element's final font size.
        for group in 0..2 {
            for &(_, id) in &self.declarations {
                let decl = &self.sheet.declarations[id];
                if decl.name.starts_with("--") || (decl.name == "font-size") != (group == 0) {
                    continue;
                }
                if decl.value.contains("var(") {
                    let mut expanded = String::new();
                    if expand(&self.vars, &decl.value, &mut expanded, &mut 32, 0) {
                        emit(&decl.name, &expanded);
                    }
                } else {
                    emit(&decl.name, &decl.value);
                }
            }
        }
        start
    }
}

fn expand(
    vars: &[(&str, &str)],
    mut value: &str,
    out: &mut String,
    steps: &mut u32,
    depth: u8,
) -> bool {
    if depth > 8 {
        return false;
    }
    while let Some((before, rest)) = value.split_once("var(") {
        if *steps == 0 || out.len() + before.len() > VALUE {
            return false;
        }
        *steps -= 1;
        out.push_str(before);
        let end = boundary(rest, |b| b == b')');
        let Some(after) = rest.get(end + 1..) else {
            return false;
        };
        let expr = &rest[..end];
        let (key, fallback) = expr
            .split_once(',')
            .map_or((expr, None), |(a, b)| (a, Some(b.trim())));
        let v = vars
            .iter()
            .rev()
            .find(|(k, _)| *k == key.trim())
            .map(|p| p.1)
            .or(fallback);
        let Some(v) = v else {
            return false;
        };
        if !expand(vars, v, out, steps, depth + 1) {
            return false;
        }
        value = after;
    }
    if out.len() + value.len() > VALUE {
        return false;
    }
    out.push_str(value);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn specificity_important_media_scoped_variables_and_inline() {
        let t = Tree::parse(
            r#"<p id='one' class="a" style="color: blue">A</p><p class=a>B</p>
        <style>:root{--ink:#acf} #one{ --ink:red } .a, p { color: var(--ink) !important; }
        p { color: lime } @media (max-width: 40em) and (prefers-color-scheme: dark) {
            .a {width:var(--unknown, calc(100% - 4px))} }</style>"#,
        )
        .unwrap();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        let mut css = sheet.resolve(Viewport {
            width: 375.,
            dark: true,
            ..Viewport::default()
        });
        css.apply(&t, 0, |_, _| ());
        let mut props = BTreeMap::new();
        for (i, want) in t.children(t.body).zip(["red", "#acf"]) {
            let depth = css.apply(&t, i, |k, v| {
                props.insert(String::from(k), String::from(v));
            });
            assert_eq!(props["color"], want);
            assert_eq!(props["width"], "calc(100% - 4px)");
            css.pop(depth);
        }
        assert!(!media("(pointer: coarse)", Viewport::default()));
        assert!(!media("print", Viewport::default()));
    }

    #[test]
    fn cyclic_custom_properties_are_dropped_without_expansion() {
        let vars = [("--a", "var(--a) var(--a)")];
        assert!(!expand(&vars, "var(--a)", &mut String::new(), &mut 32, 0));
        assert!(!expand(
            &vars,
            "var(--missing)",
            &mut String::new(),
            &mut 32,
            0
        ));
    }
}
