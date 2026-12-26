//! Apply a retained CSS cascade to a flat HTML tree. Only the layout tree
//! changes on a viewport or state change. Script text and hidden content
//! never become paint commands or hit targets.

mod generated;

use super::{
    Problem,
    css::{Computed, Decoration, Ink, Sheet, Units, Viewport},
    dom::{Node, Tree},
};
use crate::{gfx::Paint, tokens::text};
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use taffy::prelude::{Display, Style, length, percent};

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
        Self::html_styled(input, use_css, None)
    }

    pub fn html_styled(
        input: &str,
        use_css: bool,
        user_style: Option<alloc::sync::Arc<str>>,
    ) -> Result<Self, Problem> {
        let tree = Tree::parse(input)?;
        let mut document = Self {
            title: tree.title(),
            user_style,
            tree,
            ..Self::default()
        };
        document.restyle(use_css);
        document.prepare(Viewport::default())?;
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

    pub fn resize_media(&mut self, key: u32, size: (usize, usize)) {
        if self.sizes.insert(key, size) != Some(size) {
            self.stale = true;
        }
    }

    /// A fetched stylesheet or intrinsic media size changed after the
    /// last prepare. Its old boxes must not enter a script's first snapshot.
    pub fn needs_layout(&self) -> bool {
        self.stale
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
        self.links = Vec::new();
        self.animations.clear();
        self.spans.truncate(6);
        self.spans.shrink_to_fit();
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
            && !(self.sheet.dynamic
                && (old.hover, old.focus, old.focus_visible, old.active)
                    != (next.hover, next.focus, next.focus_visible, next.active))
        {
            return Ok(false);
        }
        self.spans.clear();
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
    end: usize,
    ink: Ink,
    vars: usize,
    parent: usize,
    own: bool,
    disabled: bool,
}

struct Output<'a> {
    continuations: usize,
    spans: &'a mut Vec<Span>,
    animations: &'a mut BTreeMap<(u32, u8), Vec<super::css::animation::Track>>,
    links: &'a mut Vec<String>,
    boxes: &'a mut Vec<Element>,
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
        let mut stack = Vec::<Frame>::new();
        let mut root = 16.;
        let mut i = 0;
        let mut inline = Node::default();
        inline.tag = "span".into();
        while i <= t.nodes.len() {
            while stack.last().is_some_and(|f| f.end <= i) {
                let frame = stack.pop().unwrap();
                self.generated(t, &mut css, 2, &frame, &inline, root, view)?;
                if frame.own {
                    self.drop_space(frame.parent);
                    self.boxes[frame.parent].end = self.boxes.len();
                }
                css.pop(frame.vars);
            }
            if i == t.nodes.len() {
                break;
            }
            let n = &t.nodes[i];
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
            if style.hidden || style.layout.display == Display::None {
                css.pop(vars);
                i = n.end;
                continue;
            }
            if i == 0 {
                root = style.ink.text.size;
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
                "img" | "svg" => Kind::Image,
                "video" | "audio" => Kind::Video,
                "input" | "select" | "textarea" => Kind::Field,
                "button" => Kind::Label,
                _ => Kind::Box,
            };
            if n.tag == "br" {
                self.text(parent, "\n", style.ink, true)?;
                css.pop(vars);
                i = n.end;
                continue;
            }
            if n.tag == "img" && !sizes.contains_key(&n.key) && !n.get("alt").is_empty() {
                self.text(parent, n.get("alt"), style.ink, false)?;
                css.pop(vars);
                i = n.end;
                continue;
            }
            if i == 0 || n.tag == "body" {
                kind = Kind::Box;
                style.inline = false;
                style.contents = false;
            }
            let grouped = self
                .boxes
                .get(parent)
                .is_some_and(|b| matches!(b.layout.display, Display::Flex | Display::Grid));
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
            if !own && let Some(Paint::Solid(background)) = style.decor.fill {
                ink.background = Some(background);
            }
            if matches!(kind, Kind::Image | Kind::Video) {
                intrinsic(n, &mut style.layout, sizes.get(&n.key).copied());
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
            if n.tag == "li" {
                let label = if t.nodes[n.parent].tag == "ol" {
                    let start = t.nodes[n.parent].get("start").parse::<i32>().unwrap_or(1);
                    format!("{}. ", i64::from(start) + n.position as i64 - 1)
                } else {
                    String::from("• ")
                };
                self.text(element, &label, ink, false)?;
            }
            if n.tag == "xmp" {
                self.text(element, &n.text, ink, true)?;
            }
            if matches!(kind, Kind::Image | Kind::Video | Kind::Field) {
                css.pop(vars);
                i = n.end;
                continue;
            }
            stack.push(Frame {
                host: i,
                end: n.end,
                vars,
                parent: element,
                ink,
                own,
                disabled,
            });
            self.generated(t, &mut css, 1, stack.last().unwrap(), &inline, root, view)?;
            i += 1;
        }
        Ok(())
    }
}

fn intrinsic(n: &Node, s: &mut Style, natural: Option<(usize, usize)>) {
    let fallback = if n.tag == "audio" {
        (336, 76)
    } else if n.tag == "video" {
        (320, 180)
    } else {
        (32, 32)
    };
    let (w, h) = natural.unwrap_or(fallback);
    if s.aspect_ratio.is_none() {
        s.aspect_ratio = Some((w.max(1) as f32 / h.max(1) as f32).clamp(0.001, 1000.));
    }
    s.item_is_replaced = true;
    if s.size.width.is_auto() && s.size.height.is_auto() {
        s.size.width = length(w.clamp(1, 8192) as f32);
    }
    if s.max_size.width.is_auto() {
        s.max_size.width = percent(1.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
