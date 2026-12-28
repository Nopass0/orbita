//! Retained author stylesheets, indexed selectors, cascading and computed
//! styles. The browser profile can turn author styles off at any time.
//! No rules from these documents enter the trusted Orbita design loader.
pub(super) mod animation;
pub(super) mod background;
mod computed;
mod conditions;
mod corners;
mod curve;
mod grid;
mod grouping;
pub(super) mod imports;
mod layers;
mod paths;
mod selector;
mod syntax;
mod values;

pub(super) use computed::{Computed, Decoration, Flow, Ink, Marker, Placement};
pub(super) use values::Units;

use super::dom::Tree;
use alloc::{boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};
use selector::{Selector, presence::Presence};
use syntax::{boundary, split, uncomment};

pub(super) const GRID_TRACKS: usize = 32;
const STYLES: usize = 4_096;
// This sentinel can never name a node in a bounded document.
const USER_AGENT: u16 = u16::MAX;
type Buckets = BTreeMap<u16, BTreeMap<String, Vec<usize>>>;
const DECLARATIONS: usize = 32_768;
const CANDIDATES: usize = 512;
const VARIABLES: usize = 512;
const VALUE: usize = 4_096;
const AUTHOR: u64 = 1 << 61;
const INLINE: u64 = AUTHOR | (1 << 60);
const OUTER: u64 = 1 << 62;
const IMPORTANT: u64 = 1 << 63;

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
    pub focus_visible: bool,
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
            focus_visible: false,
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
    scope: u16,
    layers: layers::Layers,
    expanded: usize,
    presence: Option<Presence>,
    origin: Option<orbita_web::Address>,
    normalized: usize,
    declarations: Vec<Declaration>,
    blocks: Vec<Block>,
    media: Vec<Condition>,
    index: [Buckets; 3],
    inline: BTreeMap<usize, usize>,
}

struct Rule {
    path_only: bool,
    selector: Selector,
    block: usize,
}

struct Block {
    scope: u16,
    layer: Option<layers::Id>,
    query: Option<usize>,
    start: usize,
    end: usize,
}

// Compile these distinctions once per declaration. In a long article the
// same reset, font or color value can be applied thousands of times.
const VARIABLE: u8 = 1;
const FONT_SIZE: u8 = 2;
const CONTENT: u8 = 4;
const COLOR_SCHEME: u8 = 8;

struct Declaration {
    scope: u16,
    // Compiled properties never grow. Do not retain two capacity words
    // per declaration or the spare bytes of a normalized URL.
    name: Box<str>,
    value: Box<str>,
    important: bool,
    kind: u8,
    expands: bool,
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

pub(super) use conditions::media;

pub(super) fn parse_color(raw: &str) -> Option<crate::Color> {
    values::color(raw)
}

pub(super) fn probe(query: &str, test: orbita_js::StyleQuery) -> bool {
    use orbita_js::StyleQuery;
    match test {
        StyleQuery::Supports => conditions::supports(query),
        StyleQuery::Media {
            width,
            height,
            density,
            dark,
            coarse,
            reduced_motion,
        } => media(
            &query.to_ascii_lowercase(),
            Viewport {
                width: f32::from(width),
                height: f32::from(height),
                ratio: f32::from(density) / 100.,
                dark,
                coarse,
                reduced_motion,
                ..Viewport::default()
            },
        ),
    }
}

impl Sheet {
    /// Release only spare slots in the large arrays. The cascade and all
    /// indices stay usable without compiling the styles again on return.
    pub(super) fn trim_capacity(&mut self) {
        self.rules.shrink_to_fit();
        self.blocks.shrink_to_fit();
        self.declarations.shrink_to_fit();
        self.media.shrink_to_fit();
        self.frames.shrink_to_fit();
    }

    #[cfg(test)]
    pub(super) fn spare_bytes(&self) -> usize {
        fn spare<T>(items: &Vec<T>) -> usize {
            (items.capacity() - items.len()) * core::mem::size_of::<T>()
        }
        spare(&self.rules)
            + spare(&self.blocks)
            + spare(&self.declarations)
            + spare(&self.media)
            + spare(&self.frames)
    }

    #[cfg(test)]
    pub fn load(tree: &Tree, external: &BTreeMap<u32, String>, enabled: bool) -> Self {
        Self::with_imports(tree, external, &BTreeMap::new(), enabled, None)
    }

    pub fn with_imports(
        tree: &Tree,
        external: &BTreeMap<u32, String>,
        imports: &BTreeMap<u32, imports::Included>,
        enabled: bool,
        user_style: Option<&str>,
    ) -> Self {
        let mut sheet = Self {
            scope: USER_AGENT,
            ..Self::default()
        };
        sheet.compile(
            include_str!("../../../../../../assets/apps/browser/v1/content.css"),
            None,
            &[],
        );
        sheet.defaults = sheet.rules.len();
        sheet.scope = 0;
        if !enabled {
            return sheet;
        }
        // Keep room for the rules that can actually match a component.
        // DOM edits call restyle, rebuilding this filter from the new tree.
        sheet.presence = Presence::large(tree, external, imports);
        for n in &tree.nodes {
            let source = match n.tag.as_str() {
                "style" if n.css_enabled() => &n.text,
                "link" if n.css_enabled() => {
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
            let nested = imports
                .get(&n.key)
                .filter(|included| match &included.inline {
                    Some(text) => n.tag == "style" && *text == *source,
                    None => n.tag == "link",
                })
                .map_or(&[][..], |included| included.rules.as_slice());
            sheet.origin = imports
                .get(&n.key)
                .filter(|root| root.inline.is_none())
                .and_then(|root| orbita_web::Address::parse(&root.base));
            sheet.scope = n.scope;
            sheet.layers.begin(n.scope);
            sheet.compile(&uncomment(source), query, nested);
            sheet.origin = None;
        }
        sheet.presence = None;
        // Verified reading styles are not DOM nodes or addressable sheets.
        // Limit them to the light tree, even when a shadow style was last.
        if let Some(css) = user_style {
            sheet.scope = 0;
            sheet.layers.begin(0);
            sheet.compile(&uncomment(css), None, &[]);
        }
        sheet.layers.finish();
        for (i, n) in tree.nodes.iter().enumerate() {
            sheet.scope = n.scope;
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
            // A custom property can expand to zero tokens. This differs
            // from the guaranteed-invalid value produced by "initial".
            if value.is_empty() && !name.starts_with("--") {
                continue;
            }
            self.responsive |= name == "color-scheme"
                || ["vw", "vh", "vmin", "vmax", "auto-fit", "auto-fill"]
                    .iter()
                    .any(|p| value.contains(p));
            let value =
                if name == "background" || name == "background-image" || name.starts_with("--") {
                    let Some(value) =
                        background::normalize(value, self.origin.as_ref(), &mut self.normalized)
                    else {
                        continue;
                    };
                    value
                } else {
                    value.into()
                };
            let kind = match name.as_str() {
                "font-size" => FONT_SIZE,
                "color-scheme" => COLOR_SCHEME,
                "content" => CONTENT,
                _ if name.starts_with("--") => VARIABLE,
                _ => 0,
            };
            self.declarations.push(Declaration {
                scope: self.scope,
                kind,
                expands: value.contains("var("),
                name: name.into_boxed_str(),
                value: value.into_boxed_str(),
                important,
            });
        }
        let end = self.declarations.len();
        if end == start {
            return None;
        }
        self.blocks.push(Block {
            scope: self.scope,
            query,
            start,
            end,
            layer: None,
        });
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
            kinds: 0,
            declarations: Vec::new(),
            candidates: Vec::new(),
            paths: paths::Paths::default(),
            budget: 1_000_000,
            animated: 0,
            scope: 0,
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
    declarations: Vec<(u64, usize)>,
    kinds: u8,
    candidates: Vec<paths::Candidate>,
    paths: paths::Paths,
    budget: usize,
    animated: usize,
    scope: u16,
}

impl<'a> Cascade<'a> {
    pub(super) fn index_paths(&mut self, tree: &Tree) {
        if self.sheet.rules.len() > 64 && tree.nodes.len() >= 256 {
            self.paths = paths::Paths::index(tree, self.sheet, self.view);
        }
    }

    pub fn pop(&mut self, depth: usize) {
        self.vars.truncate(depth);
    }
    fn gather(&mut self, key: &str, generated: usize, t: &Tree, i: usize) {
        let n = &t.nodes[i];
        let mut add = |scope| {
            if let Some(entries) = self.sheet.index[generated]
                .get(&scope)
                .and_then(|keys| keys.get(key))
            {
                let room = CANDIDATES.saturating_sub(self.candidates.len());
                self.candidates
                    .extend(entries.iter().take(room).map(|&i| paths::Candidate::new(i)));
            }
        };
        // Repeated component rules from another root must neither spend
        // our candidate budget nor displace this element's own rules.
        add(USER_AGENT);
        add(n.scope);
        if n.host {
            add(i as u16);
        }
        if n.assigned {
            add(t.nodes[n.parent].scope);
        }
    }

    fn include(&mut self, id: usize, priority: u64) {
        let block = &self.sheet.blocks[id];
        for idx in block.start..block.end {
            if self.declarations.len() >= 1024 || self.budget == 0 {
                break;
            }
            self.budget -= 1;
            let decl = &self.sheet.declarations[idx];
            self.kinds |= decl.kind;
            let rank = self.sheet.layers.weight(block.layer, decl.important);
            // The outer context wins for normal author declarations.
            // Importance reverses the boundary before inline and layer
            // priorities are considered.
            let boundary =
                if priority & AUTHOR != 0 && (block.scope != self.scope) == decl.important {
                    OUTER
                } else {
                    0
                };
            self.declarations.push((
                priority | boundary | rank | if decl.important { IMPORTANT } else { 0 },
                idx,
            ));
        }
    }

    /// Resolve origin, importance, layer order, specificity and finally
    /// source order. Do not decode CSS again on a pointer move or resize.
    pub fn apply(&mut self, t: &Tree, i: usize, emit: impl FnMut(&str, &str)) -> usize {
        self.matching(t, i, 0, emit)
    }

    pub fn has_generated(&self, side: usize) -> bool {
        !self.sheet.index[side].is_empty()
    }

    pub fn matching(
        &mut self,
        t: &Tree,
        i: usize,
        generated: usize,
        mut emit: impl FnMut(&str, &str),
    ) -> usize {
        let start = self.vars.len();
        if self.budget == 0 {
            return start;
        }
        let n = &t.nodes[i];
        self.scope = n.scope;
        self.declarations.clear();
        self.kinds = 0;
        self.candidates.clear();
        if !self.sheet.rules.is_empty() {
            let cached = self
                .paths
                .lookup(i, generated, &mut self.candidates, &mut self.budget);
            if !cached {
                if let Some(id) = n.attr("id").filter(|s| s.len() <= 512) {
                    self.gather(&format!("#{id}"), generated, t, i);
                }
                for class in n.classes().take(60).filter(|s| s.len() <= 512) {
                    self.gather(&format!(".{class}"), generated, t, i);
                }
                self.gather(&n.tag, generated, t, i);
                self.gather("*", generated, t, i);
                self.candidates.sort_unstable();
                self.candidates.dedup();
            }
            let mut best: Option<(usize, u64)> = None;
            for pos in 0..self.candidates.len() {
                if self.budget == 0 {
                    break;
                }
                self.budget -= 1;
                let entry = &mut self.candidates[pos];
                let index = entry.index();
                let rule = &self.sheet.rules[index];
                let author = index >= self.sheet.defaults;
                if !entry.matched() {
                    let block = &self.sheet.blocks[rule.block];
                    if !block.query.is_none_or(|q| self.matches[q]) {
                        entry.remember(false);
                        continue;
                    }
                    let scope = if author { block.scope } else { n.scope };
                    // Keep the candidate and budget order, but cache the
                    // rejection for light-tree paths. :host and ::slotted
                    // cannot address a node from a scope-zero stylesheet.
                    if scope == 0 && rule.selector.needs_shadow() {
                        entry.remember(false);
                        continue;
                    }
                    let matched = rule.selector.scoped(t, i, self.view, scope);
                    if rule.path_only {
                        entry.remember(matched);
                    }
                    if !matched {
                        continue;
                    }
                }
                let spec = u64::from(rule.selector.specificity) | if author { AUTHOR } else { 0 };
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
            if !cached {
                self.paths.store(i, generated, &self.candidates);
            }
        }
        if generated == 0
            && let Some(&id) = self.sheet.inline.get(&i)
        {
            self.include(id, INLINE);
        }
        // ::before/::after cannot generate a box without content. A
        // universal reset (e.g. box-sizing) still consumes the same selector
        // and declaration budgets, but needs no property evaluation.
        if generated != 0 && self.kinds & CONTENT == 0 {
            return start;
        }
        self.declarations.sort_unstable();
        if self.kinds & VARIABLE != 0 {
            for &(_, id) in &self.declarations {
                let decl = &self.sheet.declarations[id];
                if decl.kind == VARIABLE && self.vars.len() < VARIABLES {
                    // An explicit inherit must bypass any less specific
                    // declaration on this node. The parent slice also
                    // excludes other generated content on this element.
                    let value = if decl.value.eq_ignore_ascii_case("inherit")
                        || decl.value.eq_ignore_ascii_case("unset")
                    {
                        self.vars[..start]
                            .iter()
                            .rev()
                            .find(|(k, _)| *k == decl.name.as_ref())
                            .map_or("initial", |(_, value)| *value)
                    } else {
                        decl.value.as_ref()
                    };
                    self.vars.push((&decl.name, value));
                }
            }
        }
        let mut apply = |decl: &Declaration| {
            if decl.expands {
                let mut expanded = String::new();
                if expand(&self.vars, &decl.value, &mut expanded, &mut 32, 0) {
                    emit(&decl.name, &expanded);
                }
            } else {
                emit(&decl.name, &decl.value);
            }
        };
        // em lengths and light-dark() colors depend on the final computed
        // values on this element, regardless of source order.
        let early = FONT_SIZE | COLOR_SCHEME;
        if self.kinds & early != 0 {
            for &(_, id) in &self.declarations {
                let decl = &self.sheet.declarations[id];
                if decl.kind & early != 0 {
                    apply(decl);
                }
            }
        }
        for &(_, id) in &self.declarations {
            let decl = &self.sheet.declarations[id];
            if decl.kind & (VARIABLE | early) == 0 {
                apply(decl);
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
            .filter(|v| !v.eq_ignore_ascii_case("initial"))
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
    fn empty_variables_and_initial_choose_complementary_theme_values() {
        let t = Tree::parse(
            r#"<style>
            :root { --day:initial; --night: ; --Text:navy; --text:aqua }
            @media (prefers-color-scheme:dark) { :root { --day: ; --night:INITIAL } }
            p { --Text:red; --text:blue; --Text:inherit; --text:unset;
                color:var(--day,var(--Text))var(--night,var(--text)) }
            .forced { --day:initial!important; --night: ; --day: ; }
            </style><p>Auto</p><p class=forced>Forced light</p>"#,
        )
        .unwrap();
        let sheet = Sheet::load(&t, &BTreeMap::new(), true);
        for (dark, first) in [(false, "navy"), (true, "aqua")] {
            let mut cascade = sheet.resolve(Viewport {
                dark,
                ..Viewport::default()
            });
            cascade.apply(&t, 0, |_, _| ());
            for (node, expected) in t.children(t.body).zip([first, "navy"]) {
                let mut result = String::new();
                let scope = cascade.apply(&t, node, |name, value| {
                    if name == "color" {
                        result = value.into();
                    }
                });
                assert_eq!(result, expected);
                cascade.pop(scope);
            }
        }
    }

    #[test]
    fn responsive_search_keeps_one_visible_field_with_the_current_theme() {
        use super::super::document::{Document, Kind};
        use crate::{Color, gfx::Paint};
        let mut doc = Document::html(
            r#"<style>:root { --light:initial; --dark: ; }
            @media (prefers-color-scheme:dark) { :root { --light: ; --dark:initial } }
            .lg, .sm { color:var(--light,black)var(--dark,#f9f7ec);
                background:var(--light,#fff)var(--dark,#313030) }
            .sm { display:none }
            @media only screen and (width<=820px) {
                .lg { display:none }
                .sm { display:unset }
            }</style><form><input class=lg placeholder="Enter search">
            <input class=sm placeholder="Search"></form>"#,
            true,
        )
        .unwrap();
        for (width, dark, class) in [
            (1100., true, "lg"),
            (390., true, "sm"),
            (820., false, "sm"),
            (821., false, "lg"),
        ] {
            doc.prepare(Viewport {
                width,
                dark,
                ..Default::default()
            })
            .unwrap();
            let mut fields = doc.boxes.iter().filter(|e| matches!(e.kind, Kind::Field));
            let field = fields.next().unwrap();
            assert!(fields.next().is_none());
            assert_eq!(doc.tree.nodes[field.node].get("class"), class);
            assert_eq!(
                field.ink.color,
                Some(Color::rgb_hex(if dark { 0xf9f7ec } else { 0 }))
            );
            assert_eq!(
                field.decor.fill,
                Some(Paint::Solid(Color::rgb_hex(if dark {
                    0x313030
                } else {
                    0xffffff
                })))
            );
        }
    }

    #[test]
    fn inherited_and_forced_schemes_apply_before_colors_and_recompute_without_media_queries() {
        use super::super::document::Document;
        use crate::{Color, gfx::Paint};
        let mut doc = Document::html(
            r#"<style>
            :root { color-scheme:light dark }
            section { background:light-dark(white,black); color:light-dark(black,white) }
            #fixed { border:1px solid light-dark(red,blue); color-scheme:only light }
            </style>
            <section id=auto>System</section><section id=fixed>Light</section>"#,
            true,
        )
        .unwrap();
        for dark in [false, true, false] {
            doc.prepare(Viewport {
                dark,
                ..Default::default()
            })
            .unwrap();
            let element = |id| {
                doc.boxes
                    .iter()
                    .find(|e| doc.tree.nodes[e.node].get("id") == id)
                    .unwrap()
            };
            let auto = element("auto");
            let fixed = element("fixed");
            assert_eq!(
                auto.ink.color,
                Some(if dark { Color::WHITE } else { Color::BLACK })
            );
            assert_eq!(
                auto.decor.fill,
                Some(Paint::Solid(if dark { Color::BLACK } else { Color::WHITE }))
            );
            assert_eq!(fixed.ink.color, Some(Color::BLACK));
            assert_eq!(fixed.decor.border, Some(Color::rgb_hex(0xff0000)));
        }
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

#[cfg(test)]
mod shadow {
    use super::*;
    use serde_json::json;

    #[test]
    fn selectors_and_important_values_follow_encapsulation_and_slot_edges() {
        let rows = [
            json!([1, 0, "html", [], ""]),
            json!([2, 1, "head", [], ""]),
            json!([
                3,
                2,
                "style",
                [],
                "x-panel {color:orange} x-panel > strong {width:22px} button {opacity:.2} .card {padding:10px!important}"
            ]),
            json!([4, 1, "body", [], ""]),
            json!([
                5,
                4,
                "x-panel",
                [["class", "card"], ["style", "padding:16px!important"]],
                "",
                1
            ]),
            json!([6, 5, "section", [], ""]),
            json!([7, 6, "button", [], ""]),
            json!([8, 6, "slot", [["name", "title"]], ""]),
            json!([9, 8, "strong", [["slot", "title"]], "", 2]),
            json!([
                10,
                5,
                "style",
                [],
                ":host(.card) {color:red;padding:8px!important} :host > section button {opacity:.8} body button {height:0} x-panel button {left:999px} slot[name=title]::slotted(strong){color:teal;width:99px} ::slotted(*){line-height:2} strong{height:0}"
            ]),
            json!([11, 4, "button", [], ""]),
            json!([12, 4, "x-other", [], "", 1]),
            json!([13, 12, "button", [], ""]),
            json!([14, 12, "style", [], "button {opacity:.6}"]),
        ];
        let tree = Tree::replace(&rows).unwrap();
        let sheet = Sheet::load(&tree, &BTreeMap::new(), true);
        let resolve = |key| {
            let mut css = sheet.resolve(Viewport::default());
            let mut props = BTreeMap::new();
            css.apply(&tree, tree.index(key).unwrap(), |k, v| {
                props.insert(String::from(k), String::from(v));
            });
            props
        };
        assert_eq!(resolve(5)["color"], "orange");
        assert_eq!(resolve(5)["padding"], "8px");
        let inside = resolve(7);
        assert_eq!(inside["opacity"], ".8");
        assert!(!inside.contains_key("height") && !inside.contains_key("left"));
        let title = resolve(9);
        assert_eq!(title["width"], "22px");
        assert_eq!(title["line-height"], "2");
        assert_eq!(title["color"], "teal");
        assert!(!title.contains_key("height"));
        assert_eq!(resolve(11)["opacity"], ".2");
        assert_eq!(resolve(13)["opacity"], ".6");
    }
}
