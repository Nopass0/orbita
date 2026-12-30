//! Apply a retained CSS cascade to a flat HTML tree. Only the layout tree
//! changes on a viewport or state change. Script text and hidden content
//! never become paint commands or hit targets.

mod generated;
mod indicator;
mod intrinsic;
mod summary;

use super::{
    Problem,
    css::{Computed, Decoration, Flow, Ink, Marker, Sheet, Units, Viewport},
    dom::{Node, Tree},
};
use crate::{gfx::Paint, tokens::text};
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use taffy::prelude::{Display, Style};

// A paragraph and a styled fragment within one paragraph have very
// different layout costs. Keep the paragraph cap, but allow fragmented
// inline links, generated icons and highlighted words their own budget.
const PARAGRAPHS: usize = 2048;
const INLINE_SPANS: usize = 2048;
const BOXES: usize = 6144;

pub(super) struct Span {
    pub content: String,
    pub style: Ink,
    pub break_before: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Box,
    Lines { first: usize, end: usize },
    Image,
    Video,
    Indicator(indicator::Indicator),
    Field,
    Label,
}

pub(super) struct Element {
    pub layout: Style,
    pub ink: Ink,
    pub decor: Decoration,
    pub node: usize,
    pub parent: usize,
    pub end: usize,
    pub disabled: bool,
    pub kind: Kind,
}

#[derive(Default)]
pub(super) struct Document {
    pub charset: super::charset::Charset,
    pub title: String,
    pub spans: Vec<Span>,
    pub links: Vec<String>,
    pub tree: Tree,
    pub boxes: Vec<Element>,
    pub backgrounds: super::css::background::Registry,
    pub view: Viewport,
    pub theme_color: Option<crate::Color>,
    pub geometry_revision: u32,
    pub animations: BTreeMap<(u32, u8), Vec<super::css::animation::Track>>,
    pub sheet: Sheet,
    stale: bool,
    preview_only: bool,
    media: intrinsic::Media,
    pub styles: BTreeMap<u32, String>,
    pub user_style: Option<alloc::sync::Arc<str>>,
    pub imports: BTreeMap<u32, super::css::imports::Included>,
    pub sizes: BTreeMap<u32, (usize, usize)>,
}

impl Document {
    pub fn plain(input: &str) -> Self {
        Self {
            spans: vec![Span {
                content: input.replace('\r', ""),
                break_before: None,
                style: Ink {
                    text: text::MONO_MD,
                    pre: true,
                    ..Default::default()
                },
            }],
            ..Self::default()
        }
    }

    pub fn html(input: &str, use_css: bool) -> Result<Self, Problem> {
        Self::html_styled(input, use_css, false, None)
    }

    pub fn html_styled(
        input: &str,
        use_css: bool,
        scripts: bool,
        user_style: Option<alloc::sync::Arc<str>>,
    ) -> Result<Self, Problem> {
        let mut document = Self::parse_html(input, use_css, scripts, user_style)?;
        document.prepare(Viewport::default())?;
        Ok(document)
    }

    /// A navigation can discover blocking CSS from the DOM alone. Keep
    /// local styles available for the timeout path, but leave the first
    /// layout to the caller once it knows whether a sheet is in flight.
    pub fn parse_html(
        input: &str,
        use_css: bool,
        scripts: bool,
        user_style: Option<alloc::sync::Arc<str>>,
    ) -> Result<Self, Problem> {
        let tree = if scripts {
            Tree::with_scripts(input, true)?
        } else {
            Tree::parse(input)?
        };
        let mut document = Self {
            title: tree.title(),
            user_style,
            tree,
            ..Self::default()
        };
        document.restyle(use_css);
        Ok(document)
    }

    pub fn restyle(&mut self, enabled: bool) {
        self.sheet = Sheet::with_imports(
            &self.tree,
            &self.styles,
            &self.imports,
            enabled,
            self.user_style.as_deref(),
        );
        self.stale = true;
    }

    pub fn invalidate_media(&mut self) {
        self.stale = true;
    }

    /// A fetched stylesheet or intrinsic media size changed after the
    /// last prepare. Its old boxes must not enter a script's first snapshot.
    pub fn needs_layout(&self) -> bool {
        self.stale || self.media.resized
    }

    // Keep the retained DOM, stylesheet and a short textual preview. The
    // next prepare rebuilds the same boxes without reloading any resource.
    pub fn discard_layout(&mut self) {
        if self.tree.nodes.is_empty() || self.boxes.is_empty() {
            return;
        }
        // A cold page can remain around for the lifetime of the window.
        // Release geometric growth headroom without dropping DOM identity,
        // form values, script state or cached media. Do not pay this cost
        // in the parser or when switching among the three recent tabs.
        self.tree.nodes.shrink_to_fit();
        for node in &mut self.tree.nodes {
            if node.attrs.capacity() > node.attrs.len() {
                node.attrs.shrink_to_fit();
            }
        }
        self.boxes = Vec::new();
        self.sheet.trim_capacity();
        self.media = Default::default();
        self.links = Vec::new();
        self.animations.clear();
        self.backgrounds = Default::default();
        self.compact_preview();
        self.stale = true;
    }

    pub fn interactive_styles(&self) -> bool {
        self.sheet.dynamic
    }

    pub fn prepare(&mut self, next: Viewport) -> Result<bool, Problem> {
        let old = self.view;
        self.view = next;
        if self.tree.nodes.is_empty() {
            return Ok(false);
        }
        if self.stale
            || old.width != next.width
            || old.height != next.height
            || old.dark != next.dark
            || old.ratio != next.ratio
            || old.coarse != next.coarse
            || old.reduced_motion != next.reduced_motion
        {
            self.theme_color = super::phone::hint(&self.tree, next);
        }
        if !self.stale
            && !(self.sheet.responsive
                && (old.width != next.width
                    || old.height != next.height
                    || old.ratio != next.ratio
                    || old.dark != next.dark
                    || old.coarse != next.coarse
                    || old.reduced_motion != next.reduced_motion))
            && !self.sheet.interaction_changed(&self.tree, old, next)
        {
            // Natural dimensions can change existing boxes without
            // changing a single matched rule, text run or animation.
            let resized = core::mem::take(&mut self.media.resized);
            if resized {
                self.geometry_revision = self.geometry_revision.wrapping_add(1);
            }
            return Ok(resized);
        }
        self.media = Default::default();
        self.spans.clear();
        self.preview_only = false;
        self.boxes.clear();
        self.links.clear();
        self.animations.clear();
        self.backgrounds = Default::default();
        self.backgrounds.pending = true;
        let mut out = Output {
            continuations: 0,
            spans: &mut self.spans,
            animations: &mut self.animations,
            links: &mut self.links,
            boxes: &mut self.boxes,
            media: &mut self.media,
            backgrounds: &mut self.backgrounds,
        };
        out.build(&self.tree, &self.sheet, &self.sizes, next)?;
        self.sheet.responsive |= self.boxes.iter().any(|item| {
            matches!(
                item.decor.position,
                super::css::Placement::Absolute
                    | super::css::Placement::Fixed
                    | super::css::Placement::Sticky
            )
        });
        self.stale = false;
        self.geometry_revision = self.geometry_revision.wrapping_add(1);
        Ok(true)
    }
}

struct Frame {
    host: usize,
    disclosure: Option<usize>,
    end: usize,
    ink: Ink,
    vars: usize,
    parent: usize,
    own: bool,
    row_without_cells: bool,
    disabled: bool,
}

struct Output<'a> {
    continuations: usize,
    spans: &'a mut Vec<Span>,
    animations: &'a mut BTreeMap<(u32, u8), Vec<super::css::animation::Track>>,
    links: &'a mut Vec<String>,
    boxes: &'a mut Vec<Element>,
    media: &'a mut intrinsic::Media,
    backgrounds: &'a mut super::css::background::Registry,
}

impl Output<'_> {
    fn add(&mut self, mut item: Element) -> Result<usize, Problem> {
        let at = self.boxes.len();
        if at >= BOXES {
            return Err(Problem::Limit);
        }
        // Geometric Vec growth at 4096 would leave up to 4095 unused
        // copies of a layout style in a retained tab.
        if at >= 4096 && self.boxes.capacity() == at {
            self.boxes
                .try_reserve_exact((BOXES - at).min(1024))
                .map_err(|_| Problem::Limit)?;
        }
        item.end = at + 1;
        self.boxes.push(item);
        Ok(at)
    }

    /// A block made exclusively of inline boxes or parallel floats
    /// forms wrapping rows. Mixed paragraph-and-float layouts retain the
    /// block fallback until the line breaker can reserve exclusion areas.
    fn row(&mut self, parent: usize) {
        use taffy::prelude::{AlignItems, FlexDirection, FlexWrap, JustifyContent};
        let first = parent + 1;
        if self.boxes[parent].layout.display != Display::Block || first == self.boxes.len() {
            return;
        }
        let flow = self.boxes[first].decor.flow;
        if flow == Flow::Block {
            return;
        }
        let mut i = first;
        while i < self.boxes.len() {
            let child = &self.boxes[i];
            if child.decor.flow != flow {
                return;
            }
            i = child.end;
        }
        let owner = &mut self.boxes[parent];
        owner.layout.display = Display::Flex;
        owner.layout.flex_wrap = FlexWrap::Wrap;
        owner.layout.align_items = AlignItems::START;
        if flow == Flow::FloatEnd {
            owner.layout.flex_direction = FlexDirection::RowReverse;
        } else if flow == Flow::InlineBox {
            owner.layout.justify_content = if owner.ink.align == 1. {
                JustifyContent::FLEX_END
            } else if owner.ink.align == 0.5 {
                JustifyContent::CENTER
            } else {
                JustifyContent::FLEX_START
            };
        }
    }

    // An unavailable picture inherits the link colour, even when the
    // author chose it for a different surface than this image. Resolve
    // only opaque solid fills. Never guess over a gradient or an image.
    fn alt_surface(&self, mut index: usize) -> Option<crate::Color> {
        while let Some(item) = self.boxes.get(index) {
            if item.decor.image != 0 {
                return None;
            }
            match item.decor.fill {
                Some(Paint::Solid(bg)) if bg.a == 1. => return Some(bg),
                Some(Paint::Solid(bg)) if bg.a == 0. => (),
                Some(_) => return None,
                None => (),
            }
            if item.parent >= index {
                break;
            }
            index = item.parent;
        }
        None
    }

    fn drop_space(&mut self, parent: usize) {
        if self
            .spans
            .last()
            .is_some_and(|s| !s.style.pre && s.content == " ")
            && let Some(last) = self.boxes.last_mut()
            && last.parent == parent
            && let Kind::Lines { first, end } = &mut last.kind
            && *end > *first + 1
        {
            *end -= 1;
            self.spans.pop();
        }
    }

    fn text(&mut self, parent: usize, raw: &str, style: Ink, forced: bool) -> Result<(), Problem> {
        if raw.is_empty() {
            return Ok(());
        }
        let continued = self
            .boxes
            .last()
            .is_some_and(|b| b.parent == parent && matches!(b.kind, Kind::Lines { .. }));
        let mut space = !continued
            || self
                .spans
                .last()
                .is_none_or(|s| s.content.ends_with([' ', '\n']));
        let mut content = String::with_capacity(raw.len());
        if style.pre || forced {
            content.push_str(&raw.replace('\r', ""));
        } else {
            for c in raw.chars() {
                let collapse = c.is_ascii_whitespace();
                if !collapse {
                    content.push(c);
                } else if !space {
                    content.push(' ');
                }
                space = collapse;
            }
        }
        if content.is_empty() {
            return Ok(());
        }
        match style.casing {
            1 => content = content.to_uppercase(),
            2 => content = content.to_lowercase(),
            3 => {
                let mut title = String::new();
                let mut word = true;
                for c in content.chars() {
                    if word {
                        title.extend(c.to_uppercase());
                    } else {
                        title.push(c);
                    }
                    word = c.is_whitespace();
                }
                content = title;
            }
            _ => {}
        }
        if continued && self.continuations < INLINE_SPANS {
            self.continuations += 1;
        }
        if self.spans.len() >= PARAGRAPHS + self.continuations {
            return Err(Problem::Limit);
        }
        let first = self.spans.len();
        self.spans.push(Span {
            content,
            style,
            break_before: (!continued).then_some(0.),
        });
        if continued {
            if let Some(Element {
                kind: Kind::Lines { end, .. },
                ..
            }) = self.boxes.last_mut()
            {
                *end = first + 1;
            }
        } else {
            self.add(Element {
                node: style.target,
                parent,
                end: 0,
                kind: Kind::Lines {
                    first,
                    end: first + 1,
                },
                ink: style,
                decor: Decoration {
                    scale: 1.,
                    ..Default::default()
                },
                layout: Style {
                    display: Display::Block,
                    ..Default::default()
                },
                disabled: self.boxes.get(parent).is_some_and(|b| b.disabled),
            })?;
        }
        Ok(())
    }

    fn build(
        &mut self,
        t: &Tree,
        sheet: &Sheet,
        sizes: &BTreeMap<u32, (usize, usize)>,
        view: Viewport,
    ) -> Result<(), Problem> {
        let mut css = sheet.resolve(view);
        css.index_paths(t);
        let mut stack = Vec::<Frame>::new();
        let mut root = 16.;
        let mut i = 0;
        let mut image_row = (usize::MAX, None);
        let mut inline = Node::default();
        inline.tag = "span".into();
        while i <= t.nodes.len() {
            while stack.last().is_some_and(|f| f.end <= i) {
                let frame = stack.pop().unwrap();
                self.generated(t, &mut css, 2, &frame, &inline, root, view)?;
                if frame.own {
                    self.drop_space(frame.parent);
                    self.boxes[frame.parent].end = self.boxes.len();
                    // A row whose visible children are all non-cells uses
                    // a single anonymous table cell. Keep the children in
                    // normal flow inside that cell. This matters when a
                    // narrow media query stacks cells with display:block.
                    if frame.row_without_cells {
                        self.boxes[frame.parent].layout.display = Display::Block;
                    }
                    self.row(frame.parent);
                }
                css.pop(frame.vars);
            }
            if i == t.nodes.len() {
                break;
            }
            let n = &t.nodes[i];
            if stack
                .last()
                .and_then(|f| f.disclosure)
                .is_some_and(|only| only != i)
            {
                i = n.end;
                continue;
            }
            let parent = stack.last().map_or(0, |f| f.parent);
            let inherited = stack.last().map_or_else(Ink::default, |f| f.ink);
            if n.tag == "#text" {
                self.text(parent, &n.text, inherited, false)?;
                i += 1;
                continue;
            }
            let u = Units {
                em: inherited.text.size,
                root,
                view,
            };
            let mut style = Computed::initial(n, i, inherited, u);
            let vars = css.apply(t, i, |k, v| style.apply(k, v, inherited, root, view));
            style.finish_background();
            if style.hidden || style.clipped || style.layout.display == Display::None {
                css.pop(vars);
                i = n.end;
                continue;
            }
            if style.table_cell
                && let Some(frame) = stack.last_mut()
            {
                frame.row_without_cells = false;
            }
            if i == 0 {
                root = style.ink.text.size;
            }
            if n.tag == "summary" && t.nodes[n.parent].tag == "details" {
                style.ink.pointer = true;
            }
            if n.tag == "a"
                && let Some(href) = n.attr("href").filter(|v| v.len() <= super::location::LIMIT)
            {
                style.ink.link = Some(self.links.len());
                style.ink.pointer = true;
                self.links.push(href.into());
            }
            let disabled = style.disabled || stack.last().is_some_and(|f| f.disabled);
            let mut kind = match n.tag.as_str() {
                "img" | "svg" | "canvas" => Kind::Image,
                "video" | "audio" => Kind::Video,
                "input" | "select" | "textarea" => Kind::Field,
                "meter" | "progress" => Kind::Indicator(indicator::Indicator::new(n)),
                "button" => Kind::Label,
                _ => Kind::Box,
            };
            if n.tag == "br" {
                self.text(parent, "\n", style.ink, true)?;
                css.pop(vars);
                i = n.end;
                continue;
            }
            let fallback =
                n.tag == "img" && !sizes.contains_key(&n.key) && !n.get("alt").is_empty();
            if i == 0 || n.tag == "body" {
                kind = Kind::Box;
                style.inline = false;
                style.contents = false;
            }
            let grouped = self
                .boxes
                .get(parent)
                .is_some_and(|b| matches!(b.layout.display, Display::Flex | Display::Grid));
            if n.tag == "img"
                && style.inline
                && !grouped
                && style.decor.flow == Flow::Block
                && let Some(owner) = self.boxes.get_mut(parent)
            {
                if image_row.0 != parent {
                    image_row = (parent, intrinsic::image_row(t, owner.node));
                    if image_row.1 == Some(true) {
                        // A collapsed space between inline links belongs to
                        // the row, outside either link's hit rectangle.
                        use taffy::prelude::length;
                        if owner.layout.gap.width == length(0.) {
                            owner.layout.gap.width = length(owner.ink.text.size * 0.75);
                        }
                        if owner.layout.gap.height == length(0.) {
                            owner.layout.gap.height = length(owner.ink.text.size * 0.35);
                        }
                    }
                }
                if image_row.1.is_some() {
                    style.decor.flow = Flow::InlineBox;
                }
            }
            if fallback {
                self.media.fallback(n.key);
                style.ink.alt_text = true;
                if let Some(fg) = style.ink.color
                    && fg.a == 1.
                    && let Some(bg) = match style.decor.fill {
                        Some(Paint::Solid(bg)) if bg.a != 0. => Some(bg),
                        Some(Paint::Solid(_)) | None => style
                            .ink
                            .background
                            .filter(|bg| bg.a != 0.)
                            .or_else(|| self.alt_surface(parent)),
                        Some(_) => None,
                    }
                    && bg.a == 1.
                {
                    style.ink.color = Some(crate::tokens::on_surface(fg, bg));
                }
                // Honor explicit replacement geometry and keep image-only
                // rows atomic while individual resources arrive.
                if style.contents
                    || (style.inline
                        && !grouped
                        && style.decor.flow == Flow::Block
                        && style.layout.size.width.is_auto()
                        && style.layout.size.height.is_auto())
                {
                    if let Some(Paint::Solid(bg)) = style.decor.fill {
                        style.ink.background = Some(bg);
                    }
                    self.text(parent, n.get("alt"), style.ink, false)?;
                    css.pop(vars);
                    i = n.end;
                    continue;
                }
                style.inline = false;
                if !style.layout.size.height.is_auto() {
                    style.decor.clip = true;
                }
                kind = Kind::Box;
            }
            // A single glyph from an icon font participates in its text
            // run. A separate block here would force the label to a new line.
            if style.ink.symbol_font && n.end == i + 1 && style.layout.display == Display::Block {
                style.inline = true;
            }
            if style.decor.flow != Flow::Block {
                style.inline = false;
            } else if style.inline_box && !style.inline {
                style.decor.flow = Flow::InlineBox;
            }
            let own = !style.contents
                && (!style.inline
                    || grouped
                    || kind != Kind::Box
                    || matches!(
                        style.decor.position,
                        super::css::Placement::Absolute
                            | super::css::Placement::Fixed
                            | super::css::Placement::Sticky
                    ));
            let mut ink = style.ink;
            if !own {
                // Text alignment belongs to the line container. An inline
                // icon with text-align:center must not center its label.
                ink.align = inherited.align;
            }
            if !own && let Some(Paint::Solid(background)) = style.decor.fill {
                ink.background = Some(background);
            }
            if own && matches!(kind, Kind::Image | Kind::Video) {
                self.media.bind(
                    self.boxes.len(),
                    n,
                    &mut style.layout,
                    sizes.get(&n.key).copied(),
                );
            }
            if own {
                if self.animations.len() < 256 {
                    let tracks = css.animations(&style, inherited, root);
                    if !tracks.is_empty() {
                        self.animations.insert((n.key, 0), tracks);
                    }
                }
                style.decor.image = self.backgrounds.insert(style.background);
                self.drop_space(parent);
            }
            let element = if own {
                self.add(Element {
                    layout: style.layout,
                    ink,
                    decor: style.decor,
                    node: i,
                    parent,
                    end: 0,
                    kind,
                    disabled,
                })?
            } else {
                parent
            };
            if style.list_item {
                let label = match ink.marker {
                    Marker::Decimal => {
                        let start = t.nodes[n.parent].get("start").parse::<i32>().unwrap_or(1);
                        let value = n
                            .get("value")
                            .parse::<i32>()
                            .map(i64::from)
                            .unwrap_or(i64::from(start) + n.position as i64 - 1);
                        format!("{value}. ")
                    }
                    Marker::Disc => String::from("• "),
                    Marker::Circle => String::from("◦ "),
                    Marker::Square => String::from("▪ "),
                    Marker::None => String::new(),
                };
                if !label.is_empty() {
                    self.text(element, &label, ink, false)?;
                }
            }
            if n.tag == "xmp" {
                self.text(element, &n.text, ink, true)?;
            }
            if fallback {
                self.text(element, n.get("alt"), ink, false)?;
                self.boxes[element].end = self.boxes.len();
            }
            if fallback
                || matches!(kind, Kind::Image | Kind::Video | Kind::Field | Kind::Indicator(_))
            {
                css.pop(vars);
                i = n.end;
                continue;
            }
            let mut disclosure = None;
            if n.tag == "details" {
                let first = t.summary(i);
                if first.is_none() {
                    let label = if t.nodes[0].get("lang").starts_with("ru") {
                        "Подробнее"
                    } else {
                        "Details"
                    };
                    self.text(
                        element,
                        label,
                        Ink {
                            pointer: true,
                            ..ink
                        },
                        false,
                    )?;
                }
                if !n.has("open") {
                    disclosure = Some(first.unwrap_or(n.end));
                }
            }
            stack.push(Frame {
                host: i,
                disclosure,
                end: n.end,
                vars,
                parent: element,
                ink,
                own,
                row_without_cells: style.table_row,
                disabled,
            });
            self.generated(t, &mut css, 1, stack.last().unwrap(), &inline, root, view)?;
            i += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_details_keep_only_their_first_summary_in_layout() {
        let mut d = Document::html(
            r#"<details><p>Before</p><summary>Label</summary><summary>Second</summary>
            <details><summary>Nested</summary><p>Inner</p></details></details><p>After</p>"#,
            true,
        )
        .unwrap();
        let visible = |d: &Document, name: &str| d.spans.iter().any(|s| s.content == name);
        assert!(visible(&d, "Label") && visible(&d, "After"));
        assert!(!visible(&d, "Before") && !visible(&d, "Second") && !visible(&d, "Nested"));
        assert!(d.tree.nodes.iter().any(|n| n.text == "Inner"));
        let owner = d
            .tree
            .nodes
            .iter()
            .position(|n| n.tag == "details")
            .unwrap();
        let summary = d.tree.summary(owner).unwrap();
        assert!(d.tree.toggle_details(d.tree.nodes[summary].end).is_none());
        assert!(d.tree.toggle_details(summary).unwrap().1);
        d.invalidate_media();
        d.prepare(Viewport::default()).unwrap();
        assert!(visible(&d, "Before") && visible(&d, "Second") && visible(&d, "Nested"));
        assert!(!visible(&d, "Inner"));
    }

    #[test]
    fn navigation_only_defers_geometry_when_a_sheet_is_actually_pending() {
        use super::super::Tab;
        for css in [true, false] {
            let mut tab = Tab::blank(1);
            tab.history[0] = "https://example.test/".into();
            tab.prefs.css = css;
            let source = format!(
                "<link rel=stylesheet href=/catalog.css><main>{}</main>",
                "<div>Card</div>".repeat(300)
            );
            tab.accept(source.into_bytes(), "text/html").unwrap();
            assert_eq!(tab.resources.waiting_for_styles(), css);
            assert_eq!(tab.document.geometry_revision, u32::from(!css));
            assert_eq!(tab.document.boxes.is_empty(), css);
            assert_eq!(tab.document.spans.is_empty(), css);
            assert_eq!(tab.document.needs_layout(), css);
            if css {
                // CSS timeout still has the complete DOM and local rules
                // available for a single layout at the real viewport.
                tab.resources.now = 6_001;
                tab.resources.publish_styles(&mut tab.document);
                assert!(!tab.resources.waiting_for_styles());
            }
            let view = Viewport::default();
            assert_eq!(tab.document.prepare(view).unwrap(), css);
            assert_eq!(tab.document.geometry_revision, 1);
            assert_eq!(tab.document.spans.len(), 300);
            assert!(!tab.document.prepare(view).unwrap());
        }
    }

    #[test]
    fn noscript_fallback_sheet_and_body_depend_on_script_policy() {
        let html = r#"<head><noscript><link href="/off.css" rel=stylesheet></noscript></head><body>
            <noscript><h1>Fallback</h1></noscript><main>Actual</main></body>"#;
        for scripting in [true, false] {
            let doc = Document::html_styled(html, true, scripting, None).unwrap();
            assert_ne!(doc.tree.nodes.iter().any(|n| n.tag == "link"), scripting);
            assert_ne!(doc.spans.iter().any(|s| s.content == "Fallback"), scripting);
            assert!(doc.spans.iter().any(|s| s.content == "Actual"));
        }
    }

    #[test]
    fn hover_reuses_geometry_until_a_parent_sibling_or_media_rule_changes() {
        let mut d = Document::html(
            r#"<style>
            .row:hover + .note {display:none}
            .row:is(:active, :focus-within) b {display:none}
            input:focus-visible ~ i {display:none}
            @media (max-width:480px) {em {display:none}}
            </style>
            <main><em>Quiet</em><section class="row"><span>One</span><strong>Two</strong>
            <input><b>Hint</b><i>Key</i></section><div class="note">Note</div></main>"#,
            true,
        )
        .unwrap();
        let find = |tag: &str| d.tree.nodes.iter().position(|n| n.tag == tag).unwrap();
        let (text, one, two, input) = (find("em"), find("span"), find("strong"), find("input"));
        let visible = |d: &Document, value: &str| d.spans.iter().any(|s| s.content == value);
        let mut view = d.view;
        let rev = d.geometry_revision;
        view.hover = Some(text);
        assert!(!d.prepare(view).unwrap());
        assert_eq!(d.view.hover, Some(text));
        assert_eq!(d.geometry_revision, rev);
        assert!(visible(&d, "Quiet") && visible(&d, "Note"));
        view.hover = Some(one);
        assert!(d.prepare(view).unwrap());
        assert!(!visible(&d, "Note"));
        view.hover = Some(two);
        assert!(!d.prepare(view).unwrap());
        assert_eq!(d.geometry_revision, rev + 1);
        view.active = Some(two);
        assert!(d.prepare(view).unwrap());
        assert!(!visible(&d, "Hint"));
        view.active = None;
        view.focus = Some(input);
        assert!(!d.prepare(view).unwrap()); // :is still matches
        assert!(visible(&d, "Key"));
        view.focus_visible = true;
        assert!(d.prepare(view).unwrap());
        assert!(!visible(&d, "Key"));
        view.width = 390.;
        view.hover = Some(one);
        assert!(d.prepare(view).unwrap());
        assert!(!visible(&d, "Quiet"));
        view.hover = None;
        view.focus = None;
        assert!(d.prepare(view).unwrap());
        assert!(visible(&d, "Note") && visible(&d, "Key") && visible(&d, "Hint"));
    }

    #[test]
    fn floated_navigation_wraps_on_desktop_and_stacks_on_phone() {
        let mut d = Document::html(
            r#"<style>li {float:left} ul {list-style:none}
            @media (max-width:600px){li{float:none}}</style>
            <ul><li>One</li><li>Two</li></ul>"#,
            true,
        )
        .unwrap();
        for (width, expected) in [(850., Display::Flex), (390., Display::Block)] {
            d.prepare(Viewport {
                width,
                ..Viewport::default()
            })
            .unwrap();
            let list = d
                .boxes
                .iter()
                .find(|b| d.tree.nodes[b.node].tag == "ul")
                .unwrap();
            assert_eq!(list.layout.display, expected);
        }
    }

    #[test]
    fn indicators_replace_fallback_children_and_recompute_on_dom_changes() {
        let mut d = Document::html(
            "<meter>fallback</meter><progress><button>fallback</button></progress>",
            false,
        )
        .unwrap();
        let view = Viewport::default();
        d.prepare(view).unwrap();
        let mut bars = d.boxes.iter().filter(|b| matches!(b.kind, Kind::Indicator(_)));
        let meter = bars.next().unwrap();
        let progress = bars.next().unwrap();
        assert!(bars.next().is_none());
        assert!(!meter.layout.size.width.is_auto());
        assert!(!progress.layout.size.height.is_auto());
        assert_ne!(meter.layout.size.width, progress.layout.size.width);
        assert!(!d.boxes.iter().any(|b| b.kind == Kind::Label));
        assert!(d.spans.iter().all(|s| !s.content.contains("fallback")));
        let (node, before) = (progress.node, progress.kind);
        d.tree.nodes[node].attrs.push(("value".into(), ".75".into()));
        d.restyle(false);
        assert!(d.prepare(view).unwrap());
        let after = d.boxes.iter().find(|b| b.node == node).unwrap().kind;
        assert!(matches!(after, Kind::Indicator(_)));
        assert_ne!(before, after);
    }

    #[test]
    fn reuses_rules_on_resize_and_updates_visible_spans() {
        let mut d=Document::html("<main><a href='x'>A</a><p>B <em>C</em></p></main><style>@media (max-width:480px) {p{display:none}}</style>",true).unwrap();
        assert_eq!(d.links, ["x"]);
        assert_eq!(d.spans.len(), 3);
        let view = Viewport {
            width: 390.,
            ..Viewport::default()
        };
        assert!(d.prepare(view).unwrap());
        assert_eq!(d.spans.len(), 1);
        assert!(!d.prepare(view).unwrap());
        d.restyle(false);
        assert!(d.prepare(view).unwrap());
        assert_eq!(d.spans.len(), 3);
    }
}
