//! Inspectable computed style passed to Taffy and to the Orbita painter.
use super::{
    Viewport, animation,
    curve::Curve,
    grid,
    syntax::{arg, split, words},
    values::{Units, alpha, axis, color, edges, number, pair, ratio, side},
};
use crate::{
    Color,
    apps::browser::dom::Node,
    gfx::{Paint, Shadow, text::Face},
    tokens::{TextStyle, text},
};
use taffy::{prelude::*, style::Overflow};

#[derive(Clone, Copy, Default)]
pub(crate) enum Marker {
    #[default]
    Disc,
    Circle,
    Square,
    Decimal,
    None,
}

#[derive(Clone, Copy)]
pub(crate) struct Ink {
    pub text: TextStyle,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub link: Option<usize>,
    pub underline: bool,
    pub strike: bool,
    pub pre: bool,
    pub nowrap: bool,
    pub align: f32,
    pub pointer: bool,
    pub casing: u8,
    pub opacity: f32,
    pub local_alpha: f32,
    pub target: usize,
    pub marker: Marker,
    pub symbol_font: bool,
    pub alt_text: bool,
    pub symbol: Option<super::super::layout::symbols::Symbol>,
    pub border_box: bool,
    pub dark_scheme: bool,
}

impl Default for Ink {
    fn default() -> Self {
        Self {
            text: text::BODY_LG,
            color: None,
            background: None,
            link: None,
            underline: false,
            strike: false,
            pre: false,
            nowrap: false,
            align: 0.,
            pointer: false,
            casing: 0,
            opacity: 1.,
            local_alpha: 1.,
            target: 0,
            marker: Marker::default(),
            symbol_font: false,
            alt_text: false,
            symbol: None,
            border_box: false,
            dark_scheme: false,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Flow {
    #[default]
    Block,
    InlineBox,
    FloatStart,
    FloatEnd,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Decoration {
    pub position: Placement,
    pub z: Option<i32>,
    pub fill: Option<Paint>,
    pub image: u16,
    pub generated: u8,
    pub border: Option<Color>,
    pub border_visible: bool,
    // Pack the four overrides as RGBA8 rather than four optional float colors.
    pub(in crate::apps::browser) edge_colors: [u32; 4],
    pub(in crate::apps::browser) edges: u8,
    pub corners: super::corners::Corners,
    pub shadow: Option<Shadow>,
    pub clip: bool,
    pub flow: Flow,
    pub cover: bool,
    pub translate: [f32; 2],
    pub relative: [f32; 2],
    pub scale: f32,
    pub transition: f32,
    pub delay: f32,
    pub curve: Curve,
    pub properties: u16,
}

pub(crate) struct Computed {
    pub layout: Style,
    pub ink: Ink,
    pub decor: Decoration,
    pub background: super::background::Background,
    pub(super) animation: animation::Specs,
    pub inline: bool,
    pub list_item: bool,
    pub inline_box: bool,
    pub table_cell: bool,
    pub table_row: bool,
    pub clipped: bool,
    pub hidden: bool,
    pub contents: bool,
    pub disabled: bool,
}

pub(super) fn items(raw: &str) -> Option<AlignItems> {
    Some(match raw {
        "start" | "left" => AlignItems::START,
        "end" | "right" => AlignItems::END,
        "flex-start" => AlignItems::FLEX_START,
        "flex-end" => AlignItems::FLEX_END,
        "center" => AlignItems::CENTER,
        "stretch" => AlignItems::STRETCH,
        "baseline" => AlignItems::BASELINE,
        _ => return None,
    })
}

pub(super) fn self_alignment(raw: &str) -> Option<Option<AlignItems>> {
    if raw == "auto" {
        Some(None)
    } else {
        items(raw).map(Some)
    }
}

pub(super) fn align(raw: &str) -> Option<AlignContent> {
    Some(match raw {
        "start" | "left" => AlignContent::START,
        "end" | "right" => AlignContent::END,
        "flex-start" => AlignContent::FLEX_START,
        "flex-end" => AlignContent::FLEX_END,
        "center" => AlignContent::CENTER,
        "stretch" => AlignContent::STRETCH,
        "space-between" => AlignContent::SPACE_BETWEEN,
        "space-around" => AlignContent::SPACE_AROUND,
        "space-evenly" => AlignContent::SPACE_EVENLY,
        _ => return None,
    })
}

fn direction(raw: &str) -> Option<FlexDirection> {
    Some(match raw {
        "row" => FlexDirection::Row,
        "column" => FlexDirection::Column,
        "row-reverse" => FlexDirection::RowReverse,
        "column-reverse" => FlexDirection::ColumnReverse,
        _ => return None,
    })
}
fn wrapping(raw: &str) -> Option<FlexWrap> {
    Some(match raw {
        "nowrap" => FlexWrap::NoWrap,
        "wrap" => FlexWrap::Wrap,
        "wrap-reverse" => FlexWrap::WrapReverse,
        _ => return None,
    })
}

fn weight(face: Face) -> u16 {
    match face {
        Face::Sans700 | Face::Mono700 => 700,
        Face::Sans600 => 600,
        Face::Sans500 => 500,
        _ => 400,
    }
}

fn font(weight: u16, mono: bool) -> Face {
    match (weight, mono) {
        (0..550, true) => Face::Mono400,
        (_, true) => Face::Mono700,
        (0..450, _) => Face::Sans400,
        (450..550, _) => Face::Sans500,
        (550..650, _) => Face::Sans600,
        _ => Face::Sans700,
    }
}

fn is_control(tag: &str) -> bool {
    matches!(tag, "input" | "textarea" | "select" | "button")
}

impl Computed {
    pub fn finish_background(&mut self) {
        let default = if self.ink.dark_scheme {
            Color::WHITE
        } else {
            Color::BLACK
        };
        self.background
            .finish(self.ink.color.unwrap_or(default), &mut self.decor.fill);
    }

    pub fn initial(n: &Node, index: usize, parent: Ink, u: Units) -> Self {
        let tag = n.tag.as_str();
        let mut ink = parent;
        ink.target = index;
        ink.border_box = false;
        ink.marker = match tag {
            "ol" => Marker::Decimal,
            "ul" | "menu" => Marker::Disc,
            _ => parent.marker,
        };
        ink.local_alpha = 1.;
        let mut layout = Style {
            display: Display::Block,
            box_sizing: BoxSizing::ContentBox,
            ..Default::default()
        };
        let mut decor = Decoration {
            scale: 1.,
            properties: animation::ALL,
            ..Default::default()
        };
        let inline = matches!(
            tag,
            "a" | "img"
                | "strong"
                | "b"
                | "span"
                | "em"
                | "i"
                | "u"
                | "s"
                | "q"
                | "small"
                | "label"
                | "mark"
                | "sub"
                | "sup"
                | "samp"
                | "code"
                | "font"
                | "bdi"
                | "bdo"
                | "big"
                | "del"
                | "ins"
                | "tt"
                | "abbr"
                | "strike"
                | "kbd"
                | "time"
                | "cite"
                | "dfn"
                | "var"
                | "ruby"
                | "data"
                | "wbr"
                | "br"
                | "output"
        );
        let hidden = n.has("hidden")
            || matches!(
                tag,
                "script"
                    | "head"
                    | "meta"
                    | "title"
                    | "link"
                    | "base"
                    | "style"
                    | "template"
                    | "iframe"
                    | "embed"
                    | "source"
                    | "track"
                    | "option"
                    | "noembed"
                    | "object"
                    | "datalist"
            )
            || tag == "input" && n.get("type").eq_ignore_ascii_case("hidden");
        if is_control(tag)
            || matches!(
                tag,
                "img" | "video" | "audio" | "table" | "td" | "th" | "canvas" | "svg" | "hr"
            )
        {
            if let Some(v) = n.attr("width").and_then(|x| u.dimension(x)) {
                layout.size.width = v;
            }
            if let Some(v) = n.attr("height").and_then(|x| u.dimension(x)) {
                layout.size.height = v;
            }
        }
        if let Some(c) = n.attr("bgcolor").and_then(color) {
            decor.fill = Some(Paint::Solid(c));
        }
        if tag == "font"
            && let Some(c) = n.attr("color").and_then(color)
        {
            ink.color = Some(c);
        }
        if tag == "mark" {
            ink.background = Some(Color::rgb_hex(0xffef98));
            ink.color = Some(Color::BLACK);
        }
        if n.has("onclick") {
            ink.pointer = true;
        }
        if n.has("disabled") && is_control(tag) {
            ink.opacity *= 0.55;
            ink.local_alpha = 0.55;
        }
        if let Some(alignment) = n.attr("align") {
            match alignment {
                "center" => ink.align = 0.5,
                "right" => ink.align = 1.,
                _ => {}
            }
        }
        Self {
            layout,
            ink,
            decor,
            animation: Default::default(),
            background: Default::default(),
            inline,
            list_item: tag == "li",
            inline_box: false,
            table_cell: false,
            table_row: false,
            clipped: false,
            hidden,
            contents: false,
            disabled: n.has("disabled"),
        }
    }

    pub(super) fn visual(&self) -> Self {
        Self {
            layout: Style::default(),
            ink: self.ink,
            decor: self.decor,
            animation: Default::default(),
            background: Default::default(),
            inline: false,
            list_item: false,
            inline_box: false,
            table_cell: false,
            table_row: false,
            clipped: false,
            hidden: false,
            contents: false,
            disabled: false,
        }
    }

    pub fn apply(&mut self, key: &str, raw: &str, parent: Ink, root: f32, view: Viewport) {
        let s = &mut self.layout;
        let text = &mut self.ink;
        let d = &mut self.decor;
        let dark = text.dark_scheme;
        let color = |raw: &str| super::values::themed_color(raw, dark);
        let u = Units {
            em: text.text.size,
            root,
            // Within a property, colors follow the element's scheme.
            // Media queries always use the original viewport preference.
            view: Viewport { dark, ..view },
        };
        let set_size = |ink: &mut Ink, px: f32| {
            let line = ink.text.line / ink.text.size;
            ink.text.size = px.clamp(6., 128.);
            ink.text.line = ink.text.size * line;
        };
        macro_rules! set {
            ($target:expr,$value:expr) => {
                if let Some(v) = $value {
                    $target = v;
                }
            };
        }
        match key {
            "color-scheme" => set!(
                text.dark_scheme,
                super::values::scheme(raw, parent.dark_scheme, view.dark)
            ),
            "display" => {
                // The initial value is inline. A mobile media query can
                // reset a control that an earlier rule hid with none.
                let raw = match raw {
                    "initial" | "unset" => "inline",
                    other => other,
                };
                self.table_cell = raw == "table-cell";
                self.table_row = raw == "table-row";
                self.list_item = raw == "list-item";
                self.inline_box = matches!(raw, "inline-block" | "inline-flex" | "inline-grid");
                self.contents = raw == "contents";
                self.inline = matches!(raw, "inline" | "contents");
                s.display = match raw {
                    "flex" | "inline-flex" => Display::Flex,
                    "grid" | "inline-grid" => Display::Grid,
                    "none" => Display::None,
                    "table-row" => Display::Flex,
                    "block" | "inline" | "inline-block" | "flow-root" | "list-item" | "table"
                    | "table-cell" | "contents" => Display::Block,
                    _ => s.display,
                };
            }
            "color"
                if raw.eq_ignore_ascii_case("currentcolor")
                    || matches!(raw, "inherit" | "unset") =>
            {
                text.color = parent.color;
            }
            "color" => set!(text.color, color(raw).map(Some)),
            "font-size" => {
                let base = Units {
                    em: parent.text.size,
                    root,
                    view,
                };
                let n = match raw {
                    "xx-small" => Some(9.),
                    "x-small" => Some(10.),
                    "small" | "smaller" => Some(base.em * 0.84),
                    "medium" => Some(16.),
                    "large" | "larger" => Some(base.em * 1.2),
                    "x-large" => Some(24.),
                    "xx-large" => Some(32.),
                    _ => base.resolve(raw, base.em),
                };
                if let Some(n) = n {
                    set_size(text, n);
                }
            }
            "float" => {
                d.flow = match raw {
                    "left" | "inline-start" => Flow::FloatStart,
                    "right" | "inline-end" => Flow::FloatEnd,
                    "none" | "initial" | "unset" => Flow::Block,
                    _ => d.flow,
                }
            }
            "clip-path" => {
                self.clipped = matches!(
                    raw,
                    "inset(50%)" | "inset(100%)" | "circle(0)" | "circle(0%)"
                );
            }
            "list-style-type" | "list-style" => {
                for name in raw.split_ascii_whitespace() {
                    text.marker = match name {
                        "none" => Marker::None,
                        "disc" | "initial" => Marker::Disc,
                        "circle" => Marker::Circle,
                        "square" => Marker::Square,
                        "decimal" => Marker::Decimal,
                        "inherit" | "unset" => parent.marker,
                        _ => continue,
                    };
                    break;
                }
            }
            "font-family" => {
                text.symbol_font = raw
                    .as_bytes()
                    .windows(12)
                    .any(|part| part.eq_ignore_ascii_case(b"font awesome"));
                text.text.face = font(
                    weight(text.text.face),
                    raw.contains("mono") || raw.contains("Courier"),
                );
            }
            "font-weight" => {
                let w = match raw {
                    "bold" | "bolder" => 700,
                    "normal" | "lighter" => 400,
                    _ => raw.parse().unwrap_or(weight(text.text.face)),
                };
                text.text.face = font(w, matches!(text.text.face, Face::Mono400 | Face::Mono700));
            }
            "font" => {
                for word in words(raw).take(16) {
                    if word == "bold" {
                        text.text.face = Face::Sans700;
                        continue;
                    }
                    if raw.contains("mono") {
                        text.text.face = font(weight(text.text.face), true);
                    }
                    let (size, lh) = word
                        .split_once('/')
                        .map_or((word, None), |(a, b)| (a, Some(b)));
                    if (size.ends_with("px") || size.ends_with("em") || size.ends_with("%"))
                        && let Some(n) = u.resolve(size, u.em)
                    {
                        set_size(text, n);
                        if let Some(h) = lh.and_then(|h| {
                            number(h)
                                .map(|v| v * text.text.size)
                                .or_else(|| u.pixels(h))
                        }) {
                            text.text.line = h.clamp(6., 384.);
                        }
                    } else if let Ok(w @ 100..=900) = word.parse::<u16>() {
                        text.text.face = font(w, false);
                    }
                }
            }
            "line-height" => {
                if let Some(h) = number(raw)
                    .map(|v| v * u.em)
                    .or_else(|| u.resolve(raw, u.em))
                {
                    text.text.line = h.clamp(6., 384.);
                }
            }
            "letter-spacing" => set!(
                text.text.tracking,
                u.pixels(raw).map(|v| v.clamp(-u.em * 0.12, 48.))
            ),
            "text-align" => {
                text.align = match raw {
                    "center" => 0.5,
                    "end" | "right" => 1.,
                    _ => 0.,
                }
            }
            "text-decoration" | "text-decoration-line" => {
                text.underline = raw.contains("underline");
                text.strike = raw.contains("line-through");
            }
            "text-transform" => {
                text.casing = match raw {
                    "uppercase" => 1,
                    "lowercase" => 2,
                    "capitalize" => 3,
                    _ => 0,
                }
            }
            "white-space" => {
                text.pre = matches!(raw, "pre" | "pre-wrap" | "break-spaces");
                text.nowrap = raw == "nowrap";
            }
            "cursor" => text.pointer = raw == "pointer",
            "pointer-events" => self.disabled = raw == "none",
            "visibility" => self.hidden |= matches!(raw, "hidden" | "collapse"),
            "opacity" => {
                if let Some(v) = alpha(raw) {
                    text.opacity = parent.opacity * v;
                    text.local_alpha = v;
                }
            }
            "mask"
            | "-webkit-mask"
            | "mask-image"
            | "-webkit-mask-image"
            | "mask-size"
            | "-webkit-mask-size"
            | "background"
            | "background-color"
            | "background-image"
            | "background-position"
            | "background-position-x"
            | "background-position-y"
            | "background-repeat"
            | "background-size" => self.background.apply(key, raw, u, &mut d.fill),
            "box-shadow" => d.shadow = u.shadow(raw),
            "border-radius"
            | "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius" => {
                d.corners.update(key, raw, u);
            }
            "border-color" => {
                if let Some(c) = color(raw) {
                    d.border = Some(c);
                    d.edges = 0;
                } else if let Some(colors) = edges(raw, color) {
                    for (index, c) in [colors.top, colors.right, colors.bottom, colors.left]
                        .into_iter()
                        .enumerate()
                    {
                        d.set_edge(index, c);
                    }
                }
            }
            "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color" => {
                if let Some(c) = color(raw) {
                    d.set_edge(Decoration::edge_index(key), c);
                }
            }
            "border-width" => set!(s.border, edges(raw, |v| u.length(v))),
            "border-style" => d.border_visible = !matches!(raw, "none" | "hidden"),
            "border" | "border-top" | "border-bottom" | "border-left" | "border-right" => {
                let mut w = 1.;
                for value in words(raw) {
                    match value {
                        "none" | "hidden" => w = 0.,
                        "solid" | "dashed" | "dotted" | "double" => d.border_visible = true,
                        _ => {
                            if let Some(n) = u.pixels(value) {
                                w = n.clamp(0., 256.);
                            } else if let Some(c) = color(value) {
                                if key == "border" {
                                    d.border = Some(c);
                                } else {
                                    d.set_edge(Decoration::edge_index(key), c);
                                }
                            }
                        }
                    }
                }
                if key == "border" {
                    d.edges = 0;
                    s.border = length(w);
                    d.border_visible = w > 0.;
                } else {
                    side(&mut s.border, &key[7..], Some(length(w)));
                }
            }
            "object-fit" => d.cover = raw == "cover",
            "overflow" | "overflow-x" | "overflow-y" => {
                d.clip = matches!(raw, "hidden" | "clip");
                let value = if d.clip {
                    Overflow::Hidden
                } else {
                    Overflow::Visible
                };
                if key != "overflow-y" {
                    s.overflow.x = value;
                }
                if key != "overflow-x" {
                    s.overflow.y = value;
                }
            }
            "box-sizing" => {
                text.border_box = match raw {
                    "border-box" => true,
                    "inherit" => parent.border_box,
                    "content-box" | "initial" | "unset" => false,
                    _ => return,
                };
                s.box_sizing = if text.border_box {
                    BoxSizing::BorderBox
                } else {
                    BoxSizing::ContentBox
                }
            }
            "width" | "inline-size" => set!(s.size.width, u.dimension(raw)),
            "height" | "block-size" => set!(s.size.height, u.dimension(raw)),
            "min-width" | "min-inline-size" => set!(s.min_size.width, u.inset(raw)),
            "min-height" | "min-block-size" => set!(s.min_size.height, u.inset(raw)),
            "max-width" | "max-inline-size" => set!(s.max_size.width, u.inset(raw)),
            "max-height" | "max-block-size" => set!(s.max_size.height, u.inset(raw)),
            "aspect-ratio" => {
                let (a, b) = raw.split_once('/').unwrap_or((raw, "1"));
                if let (Some(w), Some(h)) = (number(a), number(b))
                    && w > 0.
                    && h > 0.
                {
                    s.aspect_ratio = Some((w / h).clamp(0.01, 100.));
                }
            }
            "position" => {
                d.position = match raw {
                    "static" | "initial" | "unset" => Placement::Static,
                    "relative" => Placement::Relative,
                    "absolute" => Placement::Absolute,
                    "sticky" | "-webkit-sticky" => Placement::Sticky,
                    "fixed" => Placement::Fixed,
                    _ => return,
                };
                s.position = if matches!(d.position, Placement::Absolute | Placement::Fixed) {
                    Position::Absolute
                } else {
                    Position::Relative
                };
            }
            "z-index" if matches!(raw, "auto" | "unset" | "initial") => d.z = None,
            "z-index" => {
                if let Ok(index) = raw.parse::<i32>() {
                    d.z = Some(index);
                }
            }
            "inset-block-start" => set!(s.inset.top, u.inset(raw)),
            "inset-block-end" => set!(s.inset.bottom, u.inset(raw)),
            "inset-inline-start" => set!(s.inset.left, u.inset(raw)),
            "inset-inline-end" => set!(s.inset.right, u.inset(raw)),
            "inset-inline" | "inset-block" => axis(&mut s.inset, key, pair(raw, |v| u.inset(v))),
            "margin-inline" | "margin-block" => axis(&mut s.margin, key, pair(raw, |v| u.inset(v))),
            "padding-inline" | "padding-block" => {
                axis(&mut s.padding, key, pair(raw, |v| u.length(v)))
            }
            "inset" => set!(s.inset, edges(raw, |v| u.inset(v))),
            "top" | "right" | "bottom" | "left" => side(&mut s.inset, key, u.inset(raw)),
            "margin" => set!(s.margin, edges(raw, |v| u.inset(v))),
            "padding" => set!(s.padding, edges(raw, |v| u.length(v))),
            _ if key.starts_with("margin-") => side(&mut s.margin, &key[7..], u.inset(raw)),
            _ if key.starts_with("padding-") => side(&mut s.padding, &key[8..], u.length(raw)),
            "flex-direction" => set!(s.flex_direction, direction(raw)),
            "flex-wrap" => set!(s.flex_wrap, wrapping(raw)),
            "flex-flow" => {
                for term in words(raw) {
                    set!(s.flex_direction, direction(term));
                    set!(s.flex_wrap, wrapping(term));
                }
            }
            "flex-basis" => set!(s.flex_basis, u.dimension(raw)),
            "flex-grow" => set!(s.flex_grow, number(raw).map(|n| n.clamp(0., 512.))),
            "flex-shrink" => set!(s.flex_shrink, number(raw).map(|n| n.clamp(0., 512.))),
            "flex" => {
                let mut grow = 1.;
                let mut shrink = 1.;
                let mut basis = percent(0.);
                match raw {
                    "none" => {
                        grow = 0.;
                        shrink = 0.;
                        basis = auto();
                    }
                    "auto" => basis = auto(),
                    "initial" => {
                        grow = 0.;
                        basis = auto();
                    }
                    _ => {
                        for (i, v) in words(raw).take(3).enumerate() {
                            if let Some(n) = number(v)
                                && i < 2
                            {
                                if i == 0 {
                                    grow = n.clamp(0., 512.);
                                } else {
                                    shrink = n.clamp(0., 512.);
                                }
                            } else {
                                set!(basis, u.dimension(v));
                            }
                        }
                    }
                }
                s.flex_grow = grow;
                s.flex_shrink = shrink;
                s.flex_basis = basis;
            }
            "justify-items" => set!(s.justify_items, items(raw)),
            "align-items" => set!(s.align_items, items(raw)),
            "align-self" => set!(s.align_self, self_alignment(raw)),
            "justify-self" => set!(s.justify_self, self_alignment(raw)),
            "place-self" => set!((s.align_self, s.justify_self), pair(raw, self_alignment)),
            "place-items" => set!((s.align_items, s.justify_items), pair(raw, items)),
            "align-content" => set!(s.align_content, align(raw)),
            "justify-content" => set!(s.justify_content, align(raw)),
            "place-content" => set!((s.align_content, s.justify_content), pair(raw, align)),
            "gap" | "grid-gap" => set!((s.gap.height, s.gap.width), pair(raw, |v| u.length(v))),
            "column-gap" | "grid-column-gap" => set!(s.gap.width, u.length(raw)),
            "row-gap" | "grid-row-gap" => set!(s.gap.height, u.length(raw)),
            _ if key == "grid" || key.starts_with("grid-") => {
                let _ = grid::apply(s, key, raw, u);
            }
            "transform" | "translate" | "scale" => d.transform(key, raw, u),
            _ if key.starts_with("transition") => animation::transition(d, key, raw),
            _ if key.starts_with("animation") => self.animation.apply(key, raw),
            _ if key.starts_with("-webkit-animation") => self.animation.apply(&key[8..], raw),
            _ => {}
        }
    }
}

impl Decoration {
    fn edge_index(name: &str) -> usize {
        match name.split('-').nth(1) {
            Some("top") => 0,
            Some("right") => 1,
            Some("bottom") => 2,
            _ => 3,
        }
    }

    fn set_edge(&mut self, index: usize, color: Color) {
        self.edges |= 1 << index;
        self.edge_colors[index] = color.to_bgra_u32().rotate_left(8);
    }

    pub fn border_colors(&self, default: Color) -> [Color; 4] {
        core::array::from_fn(|i| {
            if self.edges & (1 << i) == 0 {
                default
            } else {
                Color::hex(self.edge_colors[i])
            }
        })
    }

    fn shift(&mut self, index: usize, value: &str, u: Units) {
        if let Some(amount) = ratio(value) {
            self.relative[index] += amount;
        } else if let Some(amount) = u.pixels(value) {
            self.translate[index] += amount;
        }
    }
    fn transform(&mut self, key: &str, raw: &str, u: Units) {
        if key != "scale" {
            self.translate = [0.; 2];
            self.relative = [0.; 2];
        }
        if key != "translate" {
            self.scale = 1.;
        }
        if raw == "none" {
            return;
        }
        if key == "translate" {
            for (i, v) in words(raw).take(2).enumerate() {
                self.shift(i, v, u);
            }
            return;
        }
        if key == "scale" {
            if let Some(v) = words(raw).next().and_then(number) {
                self.scale = v.clamp(0.01, 8.);
            }
            return;
        }
        for term in words(raw).take(8) {
            if let Some(value) = arg(term, "translateX") {
                self.shift(0, value, u);
            }
            if let Some(value) = arg(term, "translateY") {
                self.shift(1, value, u);
            }
            if let Some(value) = arg(term, "translate").or_else(|| arg(term, "translate3d")) {
                for (i, v) in split(value, b',').take(2).enumerate() {
                    self.shift(i, v, u);
                }
            }
            if let Some(scale) = arg(term, "scale")
                .or_else(|| arg(term, "scale3d"))
                .and_then(|v| split(v, b',').next())
                .and_then(number)
            {
                self.scale = (self.scale * scale).clamp(0.01, 8.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::{css::Sheet, dom::Tree};
    #[test]
    fn logical_edges_and_alignment_apply_in_pairs_and_ignore_invalid_overrides() {
        let tree = Tree::parse(
            r#"<style>
            main{display:grid;font-size:20px;margin:9px;padding:6px;
                margin-inline:auto 13px;margin-block:-1px 4%;
                padding-inline:calc(1em + 2px) 12px;padding-block:8px;
                inset-inline:1px auto;inset-block:7px 13px;
                place-items:end start;place-self:auto center;place-content:space-between center;
                gap:11px 14px;
                padding-inline:3px bad;margin-block:1px 2px 3px;inset-block:1px bad;
                place-items:center wrong;place-content:start end center;place-self:end none;
                justify-self:bogus;gap:1px bad;gap:2px 3px 4px}
            @supports(padding-inline:1px 2px) and (place-self:auto center) {
                @media(max-width:600px){main{padding-inline-end:4px;place-self:stretch}}
            }
        </style><main></main>"#,
        )
        .unwrap();
        let sheet = Sheet::load(&tree, &Default::default(), true);
        let i = tree.body + 1;
        for width in [900., 390., 900.] {
            let view = Viewport {
                width,
                ..Default::default()
            };
            let parent = Ink::default();
            let mut computed = Computed::initial(
                &tree.nodes[i],
                i,
                parent,
                Units {
                    em: 16.,
                    root: 16.,
                    view,
                },
            );
            sheet
                .resolve(view)
                .apply(&tree, i, |k, v| computed.apply(k, v, parent, 16., view));
            let s = computed.layout;
            let phone = width < 600.;
            assert_eq!((s.margin.left, s.margin.right), (auto(), length(13.)));
            assert_eq!(
                (s.margin.top, s.margin.bottom),
                (length(-1.), percent(0.04))
            );
            assert_eq!(
                (s.padding.left, s.padding.right),
                (length(22.), length(if phone { 4. } else { 12. }))
            );
            assert_eq!((s.padding.top, s.padding.bottom), (length(8.), length(8.)));
            assert_eq!((s.inset.top, s.inset.bottom), (length(7.), length(13.)));
            assert_eq!((s.inset.left, s.inset.right), (length(1.), auto()));
            assert_eq!(
                (s.align_items, s.justify_items),
                (AlignItems::END, AlignItems::START)
            );
            let expected = if phone {
                (Some(AlignItems::STRETCH), Some(AlignItems::STRETCH))
            } else {
                (None, Some(AlignItems::CENTER))
            };
            assert_eq!((s.align_self, s.justify_self), expected);
            assert_eq!(
                (s.align_content, s.justify_content),
                (AlignContent::SPACE_BETWEEN, AlignContent::CENTER)
            );
            assert_eq!((s.gap.height, s.gap.width), (length(11.), length(14.)));
        }
    }

    #[test]
    fn box_lengths_follow_final_font_size_and_media_query() {
        let t=Tree::parse("<style>main{padding:1em 3px;display:flex;gap:12px;justify-content:center;font-size:18px}@media(max-width:480px){main{flex-direction:column}}</style><main/>").unwrap();
        let i = t.body + 1;
        let view = Viewport {
            width: 390.,
            ..Default::default()
        };
        let parent = Ink::default();
        let mut c = Computed::initial(
            &t.nodes[i],
            i,
            parent,
            Units {
                em: 16.,
                root: 16.,
                view,
            },
        );
        let sheet = Sheet::load(&t, &Default::default(), true);
        sheet
            .resolve(view)
            .apply(&t, i, |k, v| c.apply(k, v, parent, 16., view));
        assert_eq!(c.layout.padding.top, length(18.));
        assert_eq!(c.layout.padding.left, length(3.));
        assert_eq!(c.layout.flex_direction, FlexDirection::Column);
        assert_eq!(c.layout.display, Display::Flex);
        assert_eq!(c.layout.justify_content, JustifyContent::CENTER);
        assert_eq!(c.layout.gap.width, length(12.));
    }
}
