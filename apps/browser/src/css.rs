//! The browser owns the HTML tree, CSS and origin checks. The desktop receives
//! only bounded, typed values. Servo selectors are indexed by their rightmost
//! compound so most rules do not require a match against each element.
#[cfg(test)]
mod tests;
mod values;

use cssparser::{
    AtRuleParser, CowRcStr, Delimiter, ParseError, Parser, ParserState, QualifiedRuleParser,
    StyleSheetParser, parse_important,
};
use scraper::{ElementRef, Html, selector::Simple};
use selectors::{
    matching::{self, SelectorCaches},
    parser::{Component, Selector},
};
use std::{collections::BTreeMap, rc::Rc};
use url::Url;
pub(crate) use values::canvas_color;
pub(super) use values::{Computed, Display};

const MAX_CSS: usize = 4 * 1024 * 1024;
const MAX_SELECTORS: u16 = 2048;
const MAX_GROUP: usize = 64;
const MAX_NAME: usize = 128;
pub(super) const MAX_SHEETS: usize = 12;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Visibility {
    #[default]
    Visible,
    // Descendants may opt back in via visibility:visible.
    Invisible,
    // display:none removes the entire subtree.
    Suppressed,
}

pub(super) use orbita_sdk::view::workspace::document::Viewport;

pub(super) trait MediaQuery {
    fn media(self, input: &str) -> bool;
}

/// Media Queries level four permits comparisons in either order and a
/// lower and upper bound in one expression, e.g. (40em <= width < 80em).
fn dimension_range(input: &str, view: Viewport) -> bool {
    fn split(s: &str) -> Option<(&str, &str, &str)> {
        let at = s.find(['<', '>', '='])?;
        let op = &s[at..];
        let n = if op.starts_with(">=") || op.starts_with("<=") {
            2
        } else {
            1
        };
        Some((s[..at].trim(), &op[..n], op[n..].trim()))
    }
    let feature = |s: &str| match s {
        "width" => Some(view.width),
        "height" => Some(view.height),
        _ => None,
    };
    let compare = |a: u16, op: &str, b: u16| match op {
        "<" => a < b,
        ">" => a > b,
        "=" => a == b,
        ">=" => a >= b,
        "<=" => a <= b,
        _ => false,
    };
    let Some((a, op, b)) = split(input) else {
        return false;
    };
    if let Some((middle, last, c)) = split(b) {
        if !op.starts_with(['<', '>']) || op.as_bytes().first() != last.as_bytes().first() {
            return false;
        }
        let Some(value) = feature(middle) else {
            return false;
        };
        values::media_length(a, view).is_some_and(|n| compare(n, op, value))
            && values::media_length(c, view).is_some_and(|n| compare(value, last, n))
    } else if let Some(value) = feature(a) {
        values::media_length(b, view).is_some_and(|n| compare(value, op, n))
    } else if let Some(value) = feature(b) {
        values::media_length(a, view).is_some_and(|n| compare(n, op, value))
    } else {
        false
    }
}

fn ratio(view: Viewport, kind: &str, value: &str) -> bool {
    let (w, h) = value.split_once('/').unwrap_or((value, "1"));
    let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) else {
        return false;
    };
    if w == 0 || h == 0 {
        return false;
    }
    let left = u64::from(view.width) * u64::from(h);
    let right = u64::from(view.height) * u64::from(w);
    match kind {
        "min-aspect-ratio" => left >= right,
        "max-aspect-ratio" => left <= right,
        _ => left == right,
    }
}

fn resolution(kind: &str, value: &str) -> bool {
    let Some((size, unit)) = ["dppx", "dpcm", "dpi", "x"]
        .into_iter()
        .find_map(|unit| value.strip_suffix(unit).map(|s| (s, unit)))
    else {
        return false;
    };
    let Ok(n) = size.parse::<f32>() else {
        return false;
    };
    if !n.is_finite() || n < 0. {
        return false;
    }
    let px = match unit {
        "dpi" => n / 96.,
        "dpcm" => n * 2.54 / 96.,
        _ => n,
    };
    match kind {
        "min-resolution" => px <= 1.,
        "max-resolution" => px >= 1.,
        _ => px == 1.,
    }
}

impl MediaQuery for Viewport {
    fn media(self, input: &str) -> bool {
        if input.trim().is_empty() {
            return true;
        }
        let value = input.to_ascii_lowercase();
        value.split(',').any(|q| {
            let q = q.trim().strip_prefix("only ").unwrap_or(q.trim());
            let (invert, q) = q.strip_prefix("not ").map_or((false, q), |s| (true, s));
            let mut count = 0;
            let ok = q.split(" and ").all(|p| {
                count += 1;
                if count > 12 {
                    return false;
                }
                let p = p.trim();
                if matches!(p, "screen" | "all") {
                    return true;
                }
                let Some(condition) = p.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                    return false;
                };
                let Some((kind, val)) = condition.split_once(':') else {
                    return match condition.trim() {
                        "width" | "height" | "color" | "pointer" | "hover" | "any-hover"
                        | "any-pointer" => true,
                        "prefers-reduced-motion" => self.reduced_motion,
                        _ => dimension_range(condition, self),
                    };
                };
                let val = val.trim();
                let dimension = || values::media_length(val, self);
                match kind.trim() {
                    "prefers-color-scheme" => val == if self.dark { "dark" } else { "light" },
                    "prefers-reduced-motion" => {
                        val == if self.reduced_motion {
                            "reduce"
                        } else {
                            "no-preference"
                        }
                    }
                    "orientation" => {
                        val == if self.width > self.height {
                            "landscape"
                        } else {
                            "portrait"
                        }
                    }
                    "hover" | "any-hover" => val == "hover",
                    "pointer" | "any-pointer" => val == "fine",
                    "width" => dimension() == Some(self.width),
                    "height" => dimension() == Some(self.height),
                    "aspect-ratio" | "min-aspect-ratio" | "max-aspect-ratio" => {
                        ratio(self, kind.trim(), val)
                    }
                    "resolution" | "min-resolution" | "max-resolution" => {
                        resolution(kind.trim(), val)
                    }
                    "min-width" => dimension().is_some_and(|n| n <= self.width),
                    "max-width" => dimension().is_some_and(|n| n >= self.width),
                    "min-height" => dimension().is_some_and(|n| n <= self.height),
                    "max-height" => dimension().is_some_and(|n| n >= self.height),
                    _ => false,
                }
            });
            invert != ok
        })
    }
}

struct Declaration {
    name: String,
    value: String,
    important: bool,
}

fn rest<'i>(input: &mut Parser<'i>) -> &'i str {
    let start = input.position();
    while input.next_including_whitespace_and_comments().is_ok() {}
    input.slice_from(start).trim()
}

fn declaration(input: &mut Parser<'_>) -> Result<Declaration, ParseError<()>> {
    let name = input.expect_ident_cloned()?;
    if name.len() > MAX_NAME {
        return Err(ParseError::unexpected_token());
    }
    let name = if name.starts_with("--") {
        name.to_string()
    } else {
        name.to_ascii_lowercase()
    };
    input.expect_colon()?;
    let value = input.parse_until_before(Delimiter::Bang, |p| Ok::<_, ParseError<()>>(rest(p)))?;
    let important = input.try_parse(parse_important).is_ok();
    if value.is_empty() || value.len() > 1024 || !values::supported(&name) {
        return Err(ParseError::unexpected_token());
    }
    Ok(Declaration {
        name,
        value: value.to_owned(),
        important,
    })
}

fn declarations(input: &mut Parser<'_>) -> Vec<Declaration> {
    let mut result = Vec::new();
    while !input.is_exhausted() && result.len() < 128 {
        if let Ok(value) = input.parse_until_after(Delimiter::Semicolon, declaration) {
            result.push(value);
        }
    }
    result
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    All,
    Type,
    Class,
    Id,
}

struct Rule {
    kind: Kind,
    selector: Selector<Simple>,
    values: Rc<[Declaration]>,
    order: u16,
}

#[derive(Default)]
pub(super) struct Sheet {
    rules: BTreeMap<String, Vec<Rule>>,
    count: u16,
    viewport: Viewport,
    pub(super) responsive: bool,
}

fn depends_on_size(css: &str) -> bool {
    css.contains('%')
        || css.as_bytes().windows(2).any(|word| {
            word[0].eq_ignore_ascii_case(&b'v')
                && matches!(word[1].to_ascii_lowercase(), b'w' | b'h' | b'm')
        })
}

/// A batch is accepted only when the loader actually started both GETs.
/// A rejected candidate remains in the DOM iterator for ordinary loading.
pub(super) enum Loaded {
    One(Option<Rc<str>>),
    Pair(Option<Rc<str>>, Option<Rc<str>>),
}

type Loader<'a> = dyn FnMut(&Url, usize, Option<&str>, Option<&Url>) -> Loaded + 'a;

struct Source<'a> {
    sheet: &'a mut Sheet,
    load: &'a mut Loader<'a>,
    base: Url,
    budget: usize,
    count: usize,
    depth: u8,
}

impl Source<'_> {
    fn inline(&mut self, css: &str) {
        if self.budget < css.len() || self.sheet.count >= MAX_SELECTORS {
            return;
        }
        self.budget -= css.len();
        self.sheet.responsive |= depends_on_size(css);
        let mut parser = Parser::new(css.trim_start_matches('\u{feff}'));
        self.rules_until_full(&mut parser);
    }

    fn rules_until_full(&mut self, input: &mut Parser<'_>) {
        // A large framework bundle may contain thousands of selectors. Stop
        // tokenizing subsequent rules once the declaration index is full.
        let mut stream = StyleSheetParser::new(input, self);
        while stream.parser.sheet.count < MAX_SELECTORS && stream.next().is_some() {}
    }
    fn external(&mut self, href: &str, integrity: Option<&str>, following: Option<&str>) -> bool {
        if self.count >= MAX_SHEETS || self.depth >= 4 || self.budget == 0 || href.is_empty() {
            return false;
        }
        let Some(url) = crate::net::link(&self.base, href) else {
            return false;
        };
        self.count += 1;
        let next = following
            .filter(|s| !s.is_empty() && integrity.is_none() && self.count < MAX_SHEETS)
            .and_then(|href| crate::net::link(&self.base, href));
        match (self.load)(&url, self.budget, integrity, next.as_ref()) {
            Loaded::One(css) => {
                self.apply(url, css);
                false
            }
            Loaded::Pair(first, second) => {
                let Some(next) = next else {
                    self.apply(url, first);
                    return false;
                };
                self.count += 1;
                let room = self
                    .budget
                    .saturating_sub(first.as_deref().map_or(0, str::len));
                let second = second.filter(|s| s.len() <= room);
                // Reserve bytes for the second response while processing the
                // first one's @imports, without changing CSS cascade order.
                let reserved = second.as_deref().map_or(0, str::len);
                self.budget -= reserved;
                self.apply(url, first);
                self.budget += reserved;
                self.apply(next, second);
                true
            }
        }
    }

    fn apply(&mut self, url: Url, css: Option<Rc<str>>) {
        if let Some(css) = css {
            let old = std::mem::replace(&mut self.base, url);
            self.depth += 1;
            self.inline(&css);
            self.depth -= 1;
            self.base = old;
        }
    }
}

enum Group {
    Import(String),
    Nested,
}

impl<'i> AtRuleParser<'i> for Source<'_> {
    type Prelude = Group;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Group, ParseError<()>> {
        if self.depth >= 8 {
            return Err(ParseError::unexpected_token());
        }
        if name.eq_ignore_ascii_case("import") {
            let url = input.expect_url_or_string()?;
            let condition = rest(input);
            self.sheet.responsive |= !condition.is_empty();
            if url.len() <= 4096 && self.sheet.viewport.media(condition) {
                return Ok(Group::Import(url.to_string()));
            }
            return Err(ParseError::unexpected_token());
        }
        let condition = rest(input);
        let active = match name.to_ascii_lowercase().as_str() {
            "media" => {
                self.sheet.responsive = true;
                self.sheet.viewport.media(condition)
            }
            "layer" => true,
            "supports" => condition
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(k, v)| values::supports(k.trim(), v.trim())),
            _ => false,
        };
        active
            .then_some(Group::Nested)
            .ok_or_else(ParseError::unexpected_token)
    }

    fn rule_without_block(&mut self, prelude: Group, _: &ParserState) -> Result<(), ()> {
        if let Group::Import(url) = prelude {
            self.external(&url, None, None);
            return Ok(());
        }
        Err(())
    }

    fn parse_block(
        &mut self,
        prelude: Group,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        if !matches!(prelude, Group::Nested) {
            return Err(ParseError::unexpected_token());
        }
        self.depth += 1;
        self.rules_until_full(input);
        self.depth -= 1;
        Ok(())
    }
}

struct Indexed {
    kind: Kind,
    key: String,
    selector: Selector<Simple>,
}

fn selector(input: &mut Parser<'_>) -> Result<Indexed, ParseError<()>> {
    let raw = rest(input);
    // Bound selector recursion separately from stylesheet nesting. Reject the
    // entire complex selector instead of truncating it into a broader match.
    if raw.len() > 768 || raw.matches('(').count() > 8 || raw.split_ascii_whitespace().count() > 32
    {
        return Err(ParseError::unexpected_token());
    }
    let mut parser = Parser::new(raw);
    let selector = Selector::parse(&scraper::selector::Parser, &mut parser)
        .map_err(|_| ParseError::unexpected_token())?;
    parser.expect_exhausted()?;
    let (mut kind, mut key) = (Kind::All, "");
    for part in selector.iter() {
        let (new_kind, name): (Kind, &str) = match part {
            Component::ID(id) => (Kind::Id, id.0.as_ref()),
            Component::Class(class) => (Kind::Class, class.0.as_ref()),
            Component::LocalName(tag) => (Kind::Type, tag.lower_name.0.as_ref()),
            _ => continue,
        };
        if name.len() > MAX_NAME {
            return Err(ParseError::unexpected_token());
        }
        if (new_kind as u8) > kind as u8 {
            (kind, key) = (new_kind, name);
        }
    }
    Ok(Indexed {
        kind,
        key: key.into(),
        selector,
    })
}

impl<'i> QualifiedRuleParser<'i> for Source<'_> {
    type Prelude = Vec<Indexed>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Vec<Indexed>, ParseError<()>> {
        let mut remaining = MAX_GROUP.min((MAX_SELECTORS - self.sheet.count) as usize);
        input.parse_comma_separated(|part| {
            if remaining == 0 {
                return Err(ParseError::unexpected_token());
            }
            remaining -= 1;
            selector(part)
        })
    }
    fn parse_block(
        &mut self,
        group: Vec<Indexed>,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        let values: Rc<[Declaration]> = declarations(input).into();
        if !values.is_empty() {
            for Indexed {
                kind,
                key,
                selector,
            } in group
            {
                self.sheet.count += 1;
                self.sheet.rules.entry(key).or_default().push(Rule {
                    kind,
                    selector,
                    values: values.clone(),
                    order: self.sheet.count,
                });
            }
        }
        Ok(())
    }
}

impl Sheet {
    pub(super) fn with_links(
        tree: &Html,
        base: &Url,
        viewport: Viewport,
        allow_base: bool,
        mut load: impl FnMut(&Url, usize, Option<&str>, Option<&Url>) -> Loaded,
    ) -> Self {
        let mut sheet = Self {
            viewport,
            ..Self::default()
        };
        let mut source = Source {
            sheet: &mut sheet,
            load: &mut load,
            base: base.clone(),
            budget: MAX_CSS,
            count: 0,
            depth: 0,
        };
        let mut base_set = false;
        let mut elements = tree
            .tree
            .root()
            .descendants()
            .filter_map(ElementRef::wrap)
            .peekable();
        while let Some(node) = elements.next() {
            let name = node.value().name();
            if !source.sheet.responsive && node.attr("style").is_some_and(depends_on_size) {
                source.sheet.responsive = true;
            }
            if !matches!(name, "base" | "style" | "link")
                || node
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    // A noscript element only has children in the static
                    // tree. In that case its fallback styles apply normally.
                    .any(|ancestor| matches!(ancestor.value().name(), "template" | "svg"))
            {
                continue;
            }
            let attr = |k| node.attr(k).unwrap_or_default().trim();
            if allow_base
                && name == "base"
                && !base_set
                && let Some(url) = crate::net::link(base, attr("href"))
            {
                source.base = url;
                base_set = true;
                continue;
            }
            source.sheet.responsive |= !attr("media").is_empty();
            let mime = attr("type");
            if (!mime.is_empty() && !mime.eq_ignore_ascii_case("text/css"))
                || node.attr("disabled").is_some()
                || crate::integrity::Integrity::parse(node.attr("integrity")).is_none()
                || !viewport.media(attr("media"))
            {
                continue;
            }
            if name == "style" {
                for text in node.text() {
                    source.inline(text);
                }
            } else if name == "link" {
                let rel = attr("rel");
                if rel
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("stylesheet"))
                    && !rel
                        .split_ascii_whitespace()
                        .any(|s| s.eq_ignore_ascii_case("alternate"))
                {
                    // Batch only an immediate sibling without conditional
                    // attributes. Keep SRI and media decisions in the
                    // main path. Whitespace between links is irrelevant.
                    let following = elements
                        .peek()
                        .filter(|next| {
                            next.value().name() == "link"
                                && next.parent().map(|p| p.id()) == node.parent().map(|p| p.id())
                                && next
                                    .attr("rel")
                                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("stylesheet"))
                                && ["disabled", "type", "integrity", "media", "style"]
                                    .iter()
                                    .all(|key| next.attr(key).is_none())
                        })
                        .and_then(|next| next.attr("href"))
                        .map(str::trim);
                    if source.external(attr("href"), node.attr("integrity"), following) {
                        elements.next();
                    }
                }
            }
            if source.budget == 0 || source.sheet.count == MAX_SELECTORS {
                break;
            }
        }
        sheet
    }

    pub(super) fn resolve(
        &self,
        parent: &Computed,
        node: ElementRef<'_>,
        caches: &mut SelectorCaches,
    ) -> Computed {
        if parent.visibility == Visibility::Suppressed {
            return Computed::suppressed();
        }
        let mut matched = Vec::new();
        let element = node.value();
        if self.count != 0 {
            let mut context = matching::MatchingContext::new(
                matching::MatchingMode::Normal,
                None,
                caches,
                matching::QuirksMode::NoQuirks,
                matching::NeedsSelectorFlags::No,
                matching::MatchingForInvalidation::No,
            );
            let mut apply = |kind: Kind, key: &str| {
                if let Some(rules) = self.rules.get(key) {
                    for rule in rules {
                        if matched.len() >= 512 {
                            break;
                        }
                        if rule.kind == kind
                            && matching::matches_selector(
                                &rule.selector,
                                0,
                                None,
                                &node,
                                &mut context,
                            )
                        {
                            let weight = rule.selector.specificity();
                            for decl in rule.values.iter() {
                                matched.push((decl.important, weight, rule.order, decl));
                            }
                        }
                    }
                }
            };
            apply(Kind::All, "");
            apply(Kind::Type, element.name());
            if let Some(id) = element.id() {
                apply(Kind::Id, id);
            }
            for name in element.classes().take(128) {
                apply(Kind::Class, name);
            }
        }
        let inline = node
            .attr("style")
            .filter(|v| v.len() <= 8192)
            .map(|v| declarations(&mut Parser::new(v)))
            .unwrap_or_default();
        for decl in &inline {
            matched.push((decl.important, u32::MAX, u16::MAX, decl));
        }
        // Preserve property order inside a rule, notably shorthand/longhand
        // overrides. Invalid values leave the previous valid property intact.
        matched.sort_by_key(|&(important, weight, order, _)| (important, weight, order));
        Computed::resolve(parent, element.name(), self.viewport, &matched)
    }
}
