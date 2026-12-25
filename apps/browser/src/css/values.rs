//! Computed values for the document flow renderer. Resolve inheritance and
//! variables in the browser, retaining only numeric paint and layout hints.
use super::{Declaration, Viewport, Visibility};
use cssparser::{Parser, Token};
use cssparser_color::{Color, RgbaLegacy, hsl_to_rgb, hwb_to_rgb};
use orbita_sdk::view::workspace::document::{Block, TextAppearance};
use std::{borrow::Cow, collections::BTreeMap, rc::Rc};

type Variables = BTreeMap<String, Rc<str>>;
type Match<'a> = (bool, u32, u16, &'a Declaration);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Display {
    #[default]
    Normal,
    Block,
    Inline,
    Flex,
    Grid,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Transform {
    #[default]
    Normal,
    Upper,
    Lower,
    Capitalize,
}

#[derive(Default)]
pub(crate) struct Computed {
    pub visibility: Visibility,
    pub text: TextAppearance,
    pub block: Block,
    pub display: Display,
    pub preserve: bool,
    transform: Transform,
    font: u8,
    root: u8,
    vars: Option<Rc<Variables>>,
}

pub(super) fn supported(name: &str) -> bool {
    name.starts_with("--")
        || matches!(
            name,
            "display"
                | "visibility"
                | "color"
                | "background-color"
                | "background"
                | "font-size"
                | "font-weight"
                | "font-family"
                | "line-height"
                | "white-space"
                | "text-align"
                | "text-transform"
                | "text-decoration"
                | "text-decoration-line"
                | "padding"
                | "padding-left"
                | "padding-right"
                | "padding-top"
                | "padding-bottom"
                | "padding-inline"
                | "padding-block"
                | "margin"
                | "margin-top"
                | "margin-right"
                | "margin-bottom"
                | "margin-left"
                | "margin-inline"
                | "margin-block"
                | "border"
                | "border-width"
                | "border-color"
                | "border-radius"
                | "border-style"
                | "width"
                | "max-width"
                | "height"
                | "min-height"
                | "gap"
                | "column-gap"
                | "grid-template-columns"
                | "flex-direction"
                | "justify-content"
                | "opacity"
        )
}

pub(super) fn supports(key: &str, value: &str) -> bool {
    let mut p = Parser::new(value);
    match key {
        "display" => matches!(
            value,
            "block" | "inline" | "flex" | "grid" | "none" | "inline-block" | "contents"
        ),
        "color" | "background-color" => color(&mut p, 0).is_some() && p.is_exhausted(),
        "text-align" => matches!(value, "start" | "end" | "left" | "right" | "center"),
        _ => false,
    }
}

/// Expand values, including nested fallbacks. Never reparse the result as a
/// declaration list, a selector, HTML or an asset URL.
fn substitute<'s>(input: &'s str, vars: Option<&Variables>) -> Option<Cow<'s, str>> {
    if !input.contains("var(") {
        return Some(Cow::Borrowed(input));
    }
    let mut out = input.to_owned();
    for _ in 0..16 {
        let Some(i) = out.find("var(") else {
            return Some(Cow::Owned(out));
        };
        let inner = &out[i + 4..];
        let mut nesting = 1usize;
        let end = inner.bytes().position(|b| {
            if b == b'(' {
                nesting += 1;
            }
            if b == b')' {
                nesting -= 1;
            }
            nesting == 0
        })?;
        let expression = &inner[..end];
        let (key, fallback) = expression
            .split_once(',')
            .map_or((expression, None), |(k, v)| (k, Some(v.trim())));
        if !key.trim().starts_with("--") {
            return None;
        }
        let replacement = vars
            .and_then(|m| m.get(key.trim()))
            .map(|s| &**s)
            .or(fallback)?
            .to_owned();
        if out.len() + replacement.len() > 4096 {
            return None;
        }
        out.replace_range(i..i + 5 + end, &replacement);
    }
    None
}

fn color(p: &mut Parser<'_>, current: u32) -> Option<u32> {
    let v = match Color::parse(p).ok()? {
        Color::Rgba(v) => v,
        Color::CurrentColor => return Some(current),
        Color::Hsl(v) => {
            let (r, g, b) = hsl_to_rgb(
                v.hue.unwrap_or(0.) / 360.,
                v.saturation.unwrap_or(0.),
                v.lightness.unwrap_or(0.),
            );
            RgbaLegacy::from_floats(r, g, b, v.alpha.unwrap_or(1.))
        }
        Color::Hwb(v) => {
            let (r, g, b) = hwb_to_rgb(
                v.hue.unwrap_or(0.) / 360.,
                v.whiteness.unwrap_or(0.),
                v.blackness.unwrap_or(0.),
            );
            RgbaLegacy::from_floats(r, g, b, v.alpha.unwrap_or(1.))
        }
        _ => return None,
    };
    Some(u32::from_be_bytes([
        v.red,
        v.green,
        v.blue,
        (v.alpha.clamp(0., 1.) * 255.).round() as u8,
    ]))
}

#[derive(Clone, Copy)]
struct Units {
    em: f32,
    rem: f32,
    viewport: Viewport,
}

impl Units {
    fn length(self, p: &mut Parser<'_>, percent: f32) -> Option<f32> {
        let value = match p.next().ok()? {
            Token::Dimension { value, unit, .. } => {
                *value
                    * match unit.as_ref() {
                        "px" => 1.,
                        "pt" => 96. / 72.,
                        "em" => self.em,
                        "rem" => self.rem,
                        "ch" | "ex" => self.em * 0.5,
                        "vw" => self.viewport.width as f32 * 0.01,
                        "vh" => self.viewport.height as f32 * 0.01,
                        "vmin" => self.viewport.width.min(self.viewport.height) as f32 * 0.01,
                        "vmax" => self.viewport.width.max(self.viewport.height) as f32 * 0.01,
                        _ => return None,
                    }
            }
            Token::Number { value, .. } if *value == 0. => 0.,
            Token::Percentage { unit_value, .. } if percent >= 0. => unit_value * percent,
            _ => return None,
        };
        value.is_finite().then_some(value)
    }

    fn pixels(self, p: &mut Parser<'_>, limit: u16) -> Option<u16> {
        let value = self.length(p, self.viewport.width as f32)?;
        (value >= 0.).then(|| value.round().min(limit as f32) as u16)
    }
    fn width(self, p: &mut Parser<'_>) -> Option<i16> {
        if let Ok(n) = p.try_parse(|p| p.expect_percentage()) {
            return (n > 0.).then(|| -(n.min(1.) * 100.).round() as i16);
        }
        if p.try_parse(|p| p.expect_ident_matching("auto")).is_ok()
            || p.try_parse(|p| p.expect_ident_matching("none")).is_ok()
        {
            return Some(0);
        }
        self.pixels(p, 4096).map(|n| n as i16)
    }
    fn sides(
        self,
        p: &mut Parser<'_>,
        suffix: &str,
        margin: bool,
        block: &mut Block,
    ) -> Option<()> {
        let mut sides = [0_u16; 4];
        let mut count = 0;
        let mut auto = 0;
        while !p.is_exhausted() && count < 4 {
            if margin && p.try_parse(|v| v.expect_ident_matching("auto")).is_ok() {
                auto |= 1 << count;
            } else {
                sides[count] = self.pixels(p, 512)?;
            }
            count += 1;
        }
        if !p.is_exhausted() || count == 0 {
            return None;
        }
        let target = if margin {
            &mut block.margin
        } else {
            &mut block.padding
        };
        match (suffix, count) {
            ("", _) => {
                *target = match count {
                    1 => [sides[0]; 4],
                    2 => [sides[0], sides[1], sides[0], sides[1]],
                    3 => [sides[0], sides[1], sides[2], sides[1]],
                    _ => sides,
                };
                if margin {
                    block.center = match count {
                        1 => auto == 1,
                        2 | 3 => auto & 2 != 0,
                        _ => auto & 10 == 10,
                    };
                }
            }
            ("-inline", 1 | 2) => {
                target[3] = sides[0];
                target[1] = sides[count - 1];
                if margin {
                    block.center = auto == (1 << count) - 1;
                }
            }
            ("-block", 1 | 2) => {
                target[0] = sides[0];
                target[2] = sides[count - 1];
            }
            ("-top", 1) => target[0] = sides[0],
            ("-right", 1) => target[1] = sides[0],
            ("-bottom", 1) => target[2] = sides[0],
            ("-left", 1) => target[3] = sides[0],
            _ => return None,
        }
        Some(())
    }
}

pub(super) fn media_length(value: &str, viewport: Viewport) -> Option<u16> {
    let mut p = Parser::new(value);
    let n = Units {
        em: 16.,
        rem: 16.,
        viewport,
    }
    .length(&mut p, -1.)?;
    (n >= 0. && p.is_exhausted()).then(|| n.round() as u16)
}

fn once<T>(value: &str, parse: impl FnOnce(&mut Parser<'_>) -> Option<T>) -> Option<T> {
    let mut parser = Parser::new(value);
    let result = parse(&mut parser)?;
    parser.is_exhausted().then_some(result)
}

/// Canvas paint styles use exactly the same sRGB parser as element colors.
pub(crate) fn canvas_color(value: &str) -> Option<u32> {
    once(value, |input| color(input, 0x000000ff))
}

fn ident(value: &str) -> Option<String> {
    once(value, |p| Some(p.expect_ident().ok()?.to_ascii_lowercase()))
}

fn columns(value: &str) -> Option<u8> {
    let mut count = 0;
    let mut p = Parser::new(value);
    while let Ok(t) = p.next() {
        match t {
            Token::Dimension { .. } | Token::Percentage { .. } | Token::Ident(_) => count += 1,
            Token::Function(name) if name.eq_ignore_ascii_case("minmax") => count += 1,
            Token::Function(name) if name.eq_ignore_ascii_case("repeat") => {
                let repeat = p
                    .parse_nested_block(|inner| {
                        let n = inner.expect_integer()?;
                        inner.expect_comma()?;
                        let _ = super::rest(inner);
                        Ok::<_, cssparser::ParseError<()>>(n)
                    })
                    .ok()?;
                if !(1..=16).contains(&repeat) {
                    return None;
                }
                count += repeat;
            }
            _ => return None,
        }
        if count > 16 {
            return None;
        }
    }
    (count > 0).then_some(count.max(1) as u8)
}

impl Computed {
    pub(crate) fn hidden_field(parent: &Self) -> Self {
        Self {
            visibility: parent.visibility,
            ..Self::default()
        }
    }
    pub(crate) fn suppressed() -> Self {
        Self {
            visibility: Visibility::Suppressed,
            ..Self::default()
        }
    }

    pub(crate) fn transform<'a>(&self, s: &'a str) -> Cow<'a, str> {
        match self.transform {
            Transform::Normal => Cow::Borrowed(s),
            Transform::Upper => Cow::Owned(s.to_uppercase()),
            Transform::Lower => Cow::Owned(s.to_lowercase()),
            Transform::Capitalize => {
                let mut out = String::with_capacity(s.len());
                for word in s.split_inclusive(char::is_whitespace) {
                    let mut chars = word.chars();
                    if let Some(c) = chars.next() {
                        out.extend(c.to_uppercase());
                    }
                    out.push_str(chars.as_str());
                }
                Cow::Owned(out)
            }
        }
    }

    pub(super) fn resolve(
        parent: &Self,
        tag: &str,
        viewport: Viewport,
        matched: &[Match<'_>],
    ) -> Self {
        let font = if parent.font == 0 { 16 } else { parent.font };
        let root = if parent.root == 0 { 16 } else { parent.root };
        let mut out = Self {
            text: parent.text,
            visibility: parent.visibility,
            preserve: parent.preserve,
            transform: parent.transform,
            font,
            root,
            vars: parent.vars.clone(),
            ..Self::default()
        };
        let mut units = Units {
            em: font as f32,
            rem: root as f32,
            viewport,
        };
        for (_, _, _, d) in matched {
            if d.name.starts_with("--") {
                let vars = Rc::make_mut(out.vars.get_or_insert_with(Default::default));
                if vars.len() < 128 || vars.contains_key(&d.name) {
                    vars.insert(d.name.clone(), Rc::from(d.value.as_str()));
                }
            }
        }
        // Compute font-size before any em dimensions, independent of rule order.
        for (_, _, _, d) in matched.iter().rev() {
            if d.name == "font-size"
                && let Some(raw) = substitute(&d.value, out.vars.as_deref())
            {
                let pixels = match raw.as_ref() {
                    "small" => Some(13.),
                    "medium" => Some(16.),
                    "large" => Some(19.),
                    "larger" => Some(1.2 * units.em),
                    "smaller" => Some(0.83 * units.em),
                    _ => once(&raw, |p| units.length(p, units.em)),
                };
                if let Some(f) = pixels.filter(|n| *n >= 0.) {
                    out.font = f.round().clamp(8., 96.) as u8;
                    out.text.size = out.font;
                    units.em = out.font as f32;
                    if tag == "html" {
                        out.root = out.font;
                        units.rem = units.em;
                    }
                    break;
                }
            }
        }
        let mut flex_column = false;
        let mut grid = 0;
        let mut background = 0;
        let mut suppress = false;
        let mut border_hidden = false;
        let mut transparent = false;
        for (_, _, _, d) in matched {
            if d.name.starts_with("--") || d.name == "font-size" {
                continue;
            }
            let Some(value) = substitute(&d.value, out.vars.as_deref()) else {
                continue;
            };
            let value = value.as_ref();
            let block = &mut out.block;
            let text = &mut out.text;
            let name = d.name.as_str();
            match name {
                "display" => {
                    out.display = match ident(value).as_deref() {
                        Some("none") => {
                            suppress = true;
                            continue;
                        }
                        Some(
                            "inline" | "inline-block" | "inline-table" | "contents" | "table-cell"
                            | "ruby" | "initial" | "unset",
                        ) => Display::Inline,
                        Some("grid" | "inline-grid") => Display::Grid,
                        Some("flex" | "inline-flex") => Display::Flex,
                        Some(
                            "block" | "flow-root" | "flow" | "list-item" | "table" | "table-row"
                            | "table-row-group" | "table-header-group" | "table-footer-group"
                            | "table-column" | "table-column-group" | "table-caption",
                        ) => Display::Block,
                        Some("inherit") => parent.display,
                        _ => continue,
                    };
                    suppress = false;
                }
                "visibility" => {
                    out.visibility = match ident(value).as_deref() {
                        Some("hidden" | "collapse") => Visibility::Invisible,
                        Some("visible" | "initial") => Visibility::Visible,
                        Some("inherit" | "unset") => parent.visibility,
                        _ => continue,
                    }
                }
                "opacity" => {
                    if let Ok(n) = value.parse::<f32>() {
                        transparent = n <= 0.;
                    }
                }
                "color" => {
                    if let Some(ink) = once(value, |p| color(p, parent.text.ink)) {
                        text.ink = ink;
                    }
                }
                "background" | "background-color" => {
                    if let Some(c) = once(value, |p| color(p, text.ink)) {
                        background = c;
                    }
                }
                "font-weight" => {
                    text.weight = match value {
                        "normal" | "lighter" => 1,
                        "bold" | "bolder" => 2,
                        v => match v.parse::<u16>() {
                            Ok(1..=549) => 1,
                            Ok(550..=1000) => 2,
                            _ => continue,
                        },
                    }
                }
                "font-family" => {
                    text.face = if value
                        .split(',')
                        .any(|v| matches!(v.trim(), "monospace" | "ui-monospace"))
                    {
                        2
                    } else {
                        1
                    }
                }
                "line-height" => {
                    let n = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .map(|v| v * units.em)
                        .or_else(|| once(value, |p| units.length(p, units.em)));
                    if let Some(n) = n.filter(|n| *n >= 0.) {
                        text.line = n.round().clamp(8., 192.) as u8;
                    }
                    if value == "normal" {
                        text.line = 0;
                    }
                }
                "text-align" => {
                    text.align = match value {
                        "left" | "start" => 1,
                        "center" => 2,
                        "end" | "right" => 3,
                        _ => continue,
                    }
                }
                "white-space" => {
                    out.preserve = match value {
                        "pre" | "pre-wrap" | "break-spaces" => true,
                        "normal" | "nowrap" => false,
                        _ => continue,
                    }
                }
                "text-transform" => {
                    out.transform = match value {
                        "uppercase" => Transform::Upper,
                        "lowercase" => Transform::Lower,
                        "capitalize" => Transform::Capitalize,
                        "none" => Transform::Normal,
                        _ => continue,
                    }
                }
                "text-decoration" | "text-decoration-line" => {
                    text.decoration = match value.split_ascii_whitespace().next() {
                        Some("none") => 1,
                        Some("underline") => 2,
                        Some("line-through") => 3,
                        _ => continue,
                    }
                }
                "border" => {
                    let mut p = Parser::new(value);
                    let mut stroke = None;
                    let mut ink = None;
                    let mut hidden = false;
                    let mut valid = true;
                    while !p.is_exhausted() {
                        if let Ok(w) = p.try_parse(|p| units.pixels(p, 16).ok_or(())) {
                            stroke = Some(w);
                        } else if let Ok(c) = p.try_parse(|p| color(p, text.ink).ok_or(())) {
                            ink = Some(c);
                        } else if let Ok(s) = p.expect_ident() {
                            match s.as_ref() {
                                "solid" | "dashed" | "dotted" => (),
                                "none" | "hidden" => hidden = true,
                                _ => valid = false,
                            }
                        } else {
                            valid = false;
                            break;
                        }
                    }
                    if valid {
                        block.stroke = stroke.unwrap_or(1) as u8;
                        block.border = ink.unwrap_or(text.ink);
                        border_hidden = hidden;
                    }
                }
                "border-style" => border_hidden = matches!(value, "none" | "hidden"),
                "border-width" => {
                    if let Some(n) = once(value, |p| units.pixels(p, 16)) {
                        block.stroke = n as u8;
                    }
                }
                "border-color" => {
                    if let Some(c) = once(value, |p| color(p, text.ink)) {
                        block.border = c;
                    }
                }
                "border-radius" => {
                    if let Some(n) = units.pixels(&mut Parser::new(value), 255) {
                        block.radius = n as u8;
                    }
                }
                "width" => {
                    if let Some(n) = once(value, |p| units.width(p)) {
                        block.width = n;
                    }
                }
                "max-width" => {
                    if let Some(n) = once(value, |p| units.width(p)) {
                        block.max_width = n;
                    }
                }
                "height" | "min-height" => {
                    if let Some(n) = once(value, |p| units.pixels(p, 2048)) {
                        block.height = n;
                    }
                }
                "gap" | "column-gap" => {
                    if let Some(n) = units.pixels(&mut Parser::new(value), 256) {
                        block.gap = n;
                    }
                }
                "grid-template-columns" => {
                    if let Some(n) = columns(value) {
                        grid = n;
                    }
                }
                "flex-direction" => flex_column = matches!(value, "column" | "column-reverse"),
                "justify-content" if value == "center" => text.align = 2,
                name if name.starts_with("padding") => {
                    units.sides(&mut Parser::new(value), &name[7..], false, block);
                }
                name if name.starts_with("margin") => {
                    units.sides(&mut Parser::new(value), &name[6..], true, block);
                }
                _ => {}
            }
        }
        if suppress || transparent {
            return Self::suppressed();
        }
        if border_hidden {
            out.block.stroke = 0;
        }
        if out.display == Display::Grid && grid > 1 {
            out.block.columns = grid;
        }
        if out.display == Display::Flex && !flex_column {
            out.block.columns = 1;
        }
        out.block.background = background;
        out
    }
}
