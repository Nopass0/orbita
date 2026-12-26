//! Conditions share one evaluator for sheets and responsive resources.
//! A query has fixed limits on input size, terms and recursion depth.
use super::{
    Selector, Units, Viewport, computed, pixels, resolution,
    syntax::{arg, split, words},
    values,
};

#[derive(Clone, Copy)]
enum Query {
    Screen(Viewport),
    Supports,
}

pub(crate) fn media(query: &str, view: Viewport) -> bool {
    if query.is_empty() {
        return true;
    }
    query.len() <= 1024
        && split(query, b',').take(24).any(|group| {
            let group = group.trim_start_matches("only ");
            Query::Screen(view)
                .group(group, 0, &mut 96)
                .unwrap_or(false)
        })
}

pub(super) fn supports(test: &str) -> bool {
    test.len() <= 1024
        && Query::Supports
            .group(&test.to_ascii_lowercase(), 0, &mut 96)
            .unwrap_or(false)
}

impl Query {
    fn group(self, text: &str, depth: u8, left: &mut usize) -> Option<bool> {
        if depth > 8 || *left == 0 {
            return None;
        }
        *left -= 1;
        if let Some(rest) = text.strip_prefix("not ") {
            return Some(!self.group(rest.trim(), depth + 1, left)?);
        }
        let mut tokens = words(text);
        let mut value = self.term(tokens.next()?, depth, left)?;
        let mut mode = None;
        while let Some(op) = tokens.next() {
            if !matches!(op, "and" | "or") || mode.is_some_and(|first| first != op) {
                return None;
            }
            mode = Some(op);
            let term = self.term(tokens.next()?, depth, left)?;
            value = if op == "and" {
                value && term
            } else {
                value || term
            };
        }
        Some(value)
    }

    fn term(self, text: &str, depth: u8, left: &mut usize) -> Option<bool> {
        if *left == 0 {
            return None;
        }
        *left -= 1;
        if let Some(inner) = arg(text, "") {
            if inner.starts_with('(') || inner.starts_with("not ") || inner.starts_with("selector(")
            {
                return self.group(inner, depth + 1, left);
            }
            return Some(match self {
                Self::Screen(view) => feature(inner, view),
                Self::Supports => inner
                    .split_once(':')
                    .is_some_and(|(k, v)| declaration(k.trim(), v.trim())),
            });
        }
        match self {
            Self::Screen(_) => Some(matches!(text, "all" | "screen")),
            Self::Supports => {
                let selector = arg(text, "selector")?;
                Some(selector == "&" || Selector::parse(selector).is_some())
            }
        }
    }
}

fn aspect(raw: &str) -> Option<f32> {
    let (a, b) = raw.split_once('/').unwrap_or((raw, "1"));
    let n = values::number(a)? / values::number(b)?;
    (n > 0. && n.is_finite()).then_some(n)
}

fn dimension(key: &str, view: Viewport) -> Option<(f32, fn(&str) -> Option<f32>)> {
    match key {
        "width" | "device-width" => Some((view.width, pixels)),
        "height" | "device-height" => Some((view.height, pixels)),
        "resolution" => Some((view.ratio, resolution)),
        "aspect-ratio" | "device-aspect-ratio" => Some((view.width / view.height.max(1.), aspect)),
        _ => None,
    }
}

fn compare(a: f32, op: &str, b: f32) -> bool {
    match op {
        "=" => (a - b).abs() < 0.001,
        ">" => a > b,
        ">=" => a >= b,
        "<" => a < b,
        "<=" => a <= b,
        _ => false,
    }
}

fn split_range(text: &str) -> Option<(&str, &str, &str)> {
    let pos = text.find(['<', '>', '='])?;
    let end = pos + 1 + usize::from(text[pos + 1..].starts_with('='));
    Some((text[..pos].trim(), &text[pos..end], text[end..].trim()))
}

fn range(text: &str, view: Viewport) -> Option<bool> {
    let (l, op, r) = split_range(text)?;
    if let Some((axis, read)) = dimension(l, view) {
        return Some(compare(axis, op, read(r)?));
    }
    if let Some((key, end, upper)) = split_range(r) {
        if op.starts_with('=') || !op.starts_with(end.chars().next()?) {
            return None;
        }
        let (axis, read) = dimension(key, view)?;
        return Some(compare(read(l)?, op, axis) && compare(axis, end, read(upper)?));
    }
    let (axis, read) = dimension(r, view)?;
    Some(compare(read(l)?, op, axis))
}

fn feature(text: &str, view: Viewport) -> bool {
    let Some((key, value)) = text.split_once(':') else {
        return match text {
            "pointer" | "any-pointer" | "color" => true,
            "hover" | "any-hover" => !view.coarse,
            "prefers-reduced-motion" => view.reduced_motion,
            _ => dimension(text, view)
                .map_or_else(|| range(text, view).unwrap_or(false), |(v, _)| v > 0.),
        };
    };
    let key = key.trim();
    let v = value.trim();
    let (op, name) = if let Some(name) = key.strip_prefix("min-") {
        (">=", name)
    } else if let Some(name) = key.strip_prefix("max-") {
        ("<=", name)
    } else {
        ("=", key)
    };
    if let Some((axis, read)) = dimension(name, view) {
        return read(v).is_some_and(|target| compare(axis, op, target));
    }
    match key {
        "-webkit-min-device-pixel-ratio" => values::number(v).is_some_and(|n| view.ratio >= n),
        "-webkit-max-device-pixel-ratio" => values::number(v).is_some_and(|n| view.ratio <= n),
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
}

fn declaration(property: &str, value: &str) -> bool {
    if matches!(
        property,
        "mask" | "mask-image" | "-webkit-mask" | "-webkit-mask-image"
    ) {
        return matches!(value, "none" | "unset" | "initial")
            || super::background::mask_url(value).is_some();
    }
    if (value.is_empty() && !property.starts_with("--")) || value.contains(['{', '}', ';']) {
        return false;
    }
    let units = Units {
        em: 16.,
        root: 16.,
        view: Viewport::default(),
    };
    match property {
        p if p.starts_with("--") => p.len() > 2 && !p.contains(char::is_whitespace),
        "color-scheme" => values::scheme(value, false, false).is_some(),
        "display" => matches!(
            value,
            "grid"
                | "initial"
                | "unset"
                | "inline-grid"
                | "flex"
                | "inline-flex"
                | "block"
                | "inline"
                | "inline-block"
                | "none"
                | "table"
                | "table-row"
                | "table-cell"
        ),
        "position" => matches!(
            value,
            "static" | "relative" | "sticky" | "-webkit-sticky" | "absolute" | "fixed"
        ),
        "pointer-events" => matches!(value, "none" | "auto"),
        "box-sizing" => matches!(value, "border-box" | "content-box"),
        "mask-size" | "-webkit-mask-size" => matches!(value, "100% 100%" | "100%" | "contain"),
        "color" | "background-color" if value == "currentcolor" => true,
        "color" | "background-color" | "border-color" => values::color(value).is_some(),
        "background" | "background-image" => {
            values::paint(value).is_some() || super::background::recognized(value)
        }
        "opacity" => values::alpha(value).is_some(),
        "width" | "height" | "block-size" | "inline-size" => units.dimension(value).is_some(),
        "min-width"
        | "min-height"
        | "max-width"
        | "max-height"
        | "min-inline-size"
        | "min-block-size"
        | "max-inline-size"
        | "max-block-size"
        | "top"
        | "bottom"
        | "left"
        | "right"
        | "inset-inline-start"
        | "inset-inline-end"
        | "inset-block-start"
        | "inset-block-end"
        | "margin-inline-start"
        | "margin-inline-end"
        | "margin-block-start"
        | "margin-block-end"
        | "margin-left"
        | "margin-right"
        | "margin-top"
        | "margin-bottom" => units.inset(value).is_some(),
        "padding-inline-start"
        | "padding-inline-end"
        | "padding-block-start"
        | "padding-block-end"
        | "padding-left"
        | "padding-right"
        | "padding-top"
        | "padding-bottom"
        | "column-gap"
        | "row-gap"
        | "grid-column-gap"
        | "grid-row-gap" => units.length(value).is_some(),
        "margin-inline" | "margin-block" | "inset-inline" | "inset-block" => {
            values::pair(value, |v| units.inset(v)).is_some()
        }
        "padding-inline" | "padding-block" | "gap" | "grid-gap" => {
            values::pair(value, |v| units.length(v)).is_some()
        }
        "border-radius"
        | "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            super::corners::Corners::default().update(property, value, units)
        }
        "padding" => values::edges(value, |v| units.length(v)).is_some(),
        "margin" | "inset" => values::edges(value, |v| units.inset(v)).is_some(),
        p if p == "grid" || p.starts_with("grid-") => {
            super::grid::apply(&mut Default::default(), p, value, units).is_some()
        }
        "aspect-ratio" => aspect(value).is_some(),
        "align-items" | "justify-items" => computed::items(value).is_some(),
        "align-self" | "justify-self" => computed::self_alignment(value).is_some(),
        "justify-content" | "align-content" => computed::align(value).is_some(),
        "place-self" => values::pair(value, computed::self_alignment).is_some(),
        "place-items" => values::pair(value, computed::items).is_some(),
        "place-content" => values::pair(value, computed::align).is_some(),
        "flex-direction" => matches!(value, "row" | "column" | "row-reverse" | "column-reverse"),
        "flex-grow" | "flex-shrink" | "z-index" => values::number(value).is_some(),
        "transform" => {
            value == "none"
                || words(value).all(|f| {
                    [
                        "translate",
                        "translatex",
                        "translatey",
                        "scale",
                        "scalex",
                        "scaley",
                    ]
                    .iter()
                    .any(|n| arg(f, n).is_some())
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_intervals_density_aspect_ratio_and_boolean_conditions() {
        let phone = Viewport {
            width: 390.,
            height: 812.,
            ratio: 2.,
            coarse: true,
            ..Viewport::default()
        };
        for q in [
            "(320px <= width < 40em)",
            "(800px < height) and (pointer:coarse)",
            "screen and ((resolution >= 192dpi) or (hover))",
            "(max-aspect-ratio: 1 / 2)",
            "(1/2 > aspect-ratio)",
            "(2dppx = resolution)",
            "(height > 813px) or (390px >= width)",
            "not print and (width: 390px)",
        ] {
            assert!(media(q, phone), "{q}");
        }
        for q in [
            "(width > 390px)",
            "(320px <= width >= 200px)",
            "(1/2 < aspect-ratio)",
            "(3dppx = resolution)",
            "(not (pointer))",
            "(hover)",
            "(width:390px) and (pointer) or (height:812px)",
            "screen and",
        ] {
            assert!(!media(q, phone), "{q}");
        }
    }

    #[test]
    fn unsupported_properties_values_and_invalid_selectors_do_not_activate_rules() {
        for q in [
            "(display: grid)",
            "(margin-inline:auto 1rem) and (padding-block: 1em 12px)",
            "(place-items: start end) and (place-self:auto center)",
            "(place-content:center space-evenly) and (gap:1em 4px)",
            "(padding-block-start: 20px) and (inset-inline: 10px auto)",
            "(margin: 0 auto) and (width: min(90vw, 40rem))",
            "(position: sticky) and selector(.card:hover)",
            "selector(&)",
            "selector(x::before)",
            "selector(button:after)",
            "not (container-type:size)",
            "((color: teal) or (display:grid)) and (not (display: masonry))",
        ] {
            assert!(supports(q), "{q}");
        }
        for q in [
            "(display: masonry)",
            "(margin-block:1em 2em 3em)",
            "(padding-inline: auto)",
            "(place-items: center auto)",
            "(place-self:end what)",
            "(place-content:center space-between stretch)",
            "(gap:1em 4px 6px)",
            "(column-gap:1px 1px)",
            "(nonsense: 0)",
            "(color: #xyz)",
            "(width: 100fake)",
            "selector(:made-up)",
            "selector(x::marker)",
            "selector(x::before::after)",
            "(position: fixed) and",
            "(width:1px) or (color:red) and (display:grid)",
        ] {
            assert!(!supports(q), "{q}");
        }
    }
}
