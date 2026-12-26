//! Finite CSS values converted to logical CSS pixels. Viewport zoom is a
//! final transform in the painter, keeping media queries in CSS pixels.
use super::{
    Viewport,
    syntax::{arg, boundary, split, words},
};
use crate::{
    Color,
    gfx::{Paint, Shadow},
};
use taffy::prelude::*;

pub(super) fn number(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= 1_000_000.)
}

pub(super) fn ratio(raw: &str) -> Option<f32> {
    number(raw.strip_suffix('%')?).map(|v| (v / 100.).clamp(-64., 64.))
}

pub(super) fn alpha(raw: &str) -> Option<f32> {
    ratio(raw).or_else(|| number(raw)).map(|v| v.clamp(0., 1.))
}

#[derive(Clone, Copy)]
pub(crate) struct Units {
    pub em: f32,
    pub root: f32,
    pub view: Viewport,
}

impl Units {
    pub fn pixels(self, raw: &str) -> Option<f32> {
        self.resolve(raw, self.view.width)
    }

    pub fn resolve(self, raw: &str, base: f32) -> Option<f32> {
        self.expr(raw.trim(), base, 0)
    }

    fn expr(self, raw: &str, base: f32, depth: u8) -> Option<f32> {
        if depth > 8 || raw.len() > 512 || raw.is_empty() {
            return None;
        }
        if let Some(expr) = arg(raw, "calc").or_else(|| arg(raw, "")) {
            let mut pending = 0.;
            let mut part = None;
            let mut op = "+";
            for item in words(expr).take(48) {
                if matches!(item, "+" | "-" | "*" | "/") {
                    op = item;
                    continue;
                }
                let n = self.expr(item, base, depth + 1)?;
                match op {
                    "+" | "-" => {
                        pending += part.take().unwrap_or(0.);
                        part = Some(if op == "-" { -n } else { n });
                    }
                    "*" => part = Some(part? * n),
                    "/" => part = Some(part? / n),
                    _ => return None,
                }
            }
            let value: f32 = pending + part?;
            return value.is_finite().then(|| value.clamp(-32768., 32768.));
        }
        for kind in ["min", "max", "clamp"] {
            if let Some(args) = arg(raw, kind) {
                let mut terms = split(args, b',')
                    .take(12)
                    .map(|v| self.expr(v, base, depth + 1));
                let mut value = terms.next()??;
                if kind == "clamp" {
                    let preferred = terms.next()??;
                    let last = terms.next()??;
                    return Some(preferred.min(last).max(value));
                }
                for next in terms {
                    value = if kind == "min" {
                        value.min(next?)
                    } else {
                        value.max(next?)
                    };
                }
                return Some(value);
            }
        }
        let at = raw
            .find(|c: char| c.is_ascii_alphabetic() || c == '%')
            .unwrap_or(raw.len());
        let n = number(&raw[..at])?;
        let unit = match &raw[at..] {
            "" | "px" => 1.,
            "%" => base / 100.,
            "em" => self.em,
            "rem" => self.root,
            "ch" | "ex" => self.em * 0.5,
            "lh" => self.em * 1.35,
            "vw" | "svw" | "dvw" | "lvw" => self.view.width / 100.,
            "vh" | "svh" | "dvh" | "lvh" => self.view.height / 100.,
            "vmin" => self.view.width.min(self.view.height) / 100.,
            "vmax" => self.view.width.max(self.view.height) / 100.,
            "pt" => 96. / 72.,
            "pc" => 16.,
            "in" => 96.,
            "cm" => 96. / 2.54,
            "mm" => 96. / 25.4,
            "q" => 96. / 101.6,
            _ => return None,
        };
        Some((unit * n).clamp(-32768., 32768.))
    }

    pub fn dimension(self, raw: &str) -> Option<Dimension> {
        match raw {
            "auto" | "initial" => Some(auto()),
            "min-content" => Some(Dimension::min_content()),
            "max-content" => Some(Dimension::max_content()),
            "fit-content" => Some(Dimension::fit_content()),
            _ => ratio(raw)
                .map(|v| percent(v.max(0.)))
                .or_else(|| self.pixels(raw).map(|v| length(v.max(0.)))),
        }
    }

    pub fn inset(self, raw: &str) -> Option<LengthPercentageAuto> {
        if matches!(raw, "auto" | "none" | "initial" | "unset") {
            return Some(auto());
        }
        ratio(raw)
            .map(percent)
            .or_else(|| self.pixels(raw).map(length))
    }

    pub fn length(self, raw: &str) -> Option<LengthPercentage> {
        ratio(raw)
            .map(|v| percent(v.max(0.)))
            .or_else(|| self.pixels(raw).map(|v| length(v.max(0.))))
    }

    pub fn shadow(self, raw: &str) -> Option<Shadow> {
        let mut n = [0.; 4];
        let mut i = 0;
        let mut ink = Color::BLACK.with_alpha(0.22);
        for value in words(split(raw, b',').next()?) {
            if let Some(v) = self.pixels(value)
                && i < n.len()
            {
                n[i] = v;
                i += 1;
            } else if let Some(c) = themed_color(value, self.view.dark) {
                ink = c;
            } else {
                return None;
            }
        }
        if i < 2 {
            return None;
        }
        Some(Shadow::new(
            n[0].clamp(-512., 512.),
            n[1].clamp(-512., 512.),
            n[2].clamp(0., 96.),
            n[3].clamp(-64., 64.),
            ink,
        ))
    }
}

/// Parse both axes before changing either one. The second component
/// defaults only when absent, never when invalid.
pub(super) fn pair<T: Copy>(raw: &str, parse: impl Fn(&str) -> Option<T>) -> Option<(T, T)> {
    let mut parts = words(raw);
    let first = parse(parts.next()?)?;
    let last = match parts.next() {
        Some(value) => parse(value)?,
        None => first,
    };
    parts.next().is_none().then_some((first, last))
}

pub(super) fn axis<T>(edges: &mut Rect<T>, key: &str, parsed: Option<(T, T)>) {
    if let Some((first, last)) = parsed {
        if key.ends_with("-inline") {
            (edges.left, edges.right) = (first, last);
        } else {
            (edges.top, edges.bottom) = (first, last);
        }
    }
}

pub(super) fn edges<T: Copy>(raw: &str, parse: impl Fn(&str) -> Option<T>) -> Option<Rect<T>> {
    let mut list = words(raw).map(parse);
    let top = list.next()??;
    let right = list.next().unwrap_or(Some(top))?;
    let bottom = list.next().unwrap_or(Some(top))?;
    let left = list.next().unwrap_or(Some(right))?;
    if list.next().is_some() {
        return None;
    }
    Some(Rect {
        top,
        right,
        bottom,
        left,
    })
}

pub(super) fn side<T: Copy>(edges: &mut Rect<T>, name: &str, v: Option<T>) {
    let Some(value) = v else { return };
    match name {
        "top" | "block-start" => edges.top = value,
        "right" | "inline-end" => edges.right = value,
        "bottom" | "block-end" => edges.bottom = value,
        "left" | "inline-start" => edges.left = value,
        "block" => {
            edges.top = value;
            edges.bottom = value;
        }
        "inline" => {
            edges.left = value;
            edges.right = value;
        }
        _ => {}
    }
}

pub(super) fn color(raw: &str) -> Option<Color> {
    themed_color(raw, false)
}

pub(super) fn scheme(raw: &str, inherited: bool, preferred: bool) -> Option<bool> {
    match raw {
        "normal" | "initial" => return Some(false),
        "inherit" | "unset" => return Some(inherited),
        _ => {}
    }
    let (mut light, mut dark, mut only) = (false, false, false);
    for term in raw.split_ascii_whitespace() {
        match term {
            "light" => light = true,
            "dark" => dark = true,
            "only" if !only => only = true,
            _ => return None,
        }
    }
    (light || dark).then_some(dark && (preferred || !light))
}

pub(super) fn themed_color(raw: &str, dark: bool) -> Option<Color> {
    parse_color(raw.trim(), 0, dark)
}

fn parse_color(raw: &str, depth: u8, dark: bool) -> Option<Color> {
    if raw.len() > 256 || raw.is_empty() || depth >= 6 {
        return None;
    }
    if let Some(args) = arg(raw, "light-dark") {
        if args.ends_with(',') {
            return None;
        }
        let mut choices = split(args, b',');
        let day = parse_color(choices.next()?, depth + 1, dark)?;
        let night = parse_color(choices.next()?, depth + 1, dark)?;
        return choices
            .next()
            .is_none()
            .then_some(if dark { night } else { day });
    }
    if let Some(args) = arg(raw, "color-mix") {
        // CSS Color 5. Omitted weights are complementary. Totals below
        // 100% leave a transparent remainder after premultiplied mixing.
        if args.ends_with(',') {
            return None;
        }
        let mut args = split(args, b',');
        let mut space = words(args.next()?);
        if !space.next()?.eq_ignore_ascii_case("in")
            || !space.next()?.eq_ignore_ascii_case("srgb")
            || space.next().is_some()
        {
            return None;
        }
        let stop = |raw: &str| {
            let mut parts = words(raw);
            let name = parts.next()?;
            let (name, weight) = match parts.next() {
                Some(value) if name.ends_with('%') => (value, Some(ratio(name)?)),
                Some(weight) => (name, Some(ratio(weight)?)),
                None => (name, None),
            };
            if parts.next().is_some() || weight.is_some_and(|v| !(0. ..=1.).contains(&v)) {
                return None;
            }
            Some((parse_color(name, depth + 1, dark)?, weight))
        };
        let (left, a) = stop(args.next()?)?;
        let (right, b) = stop(args.next()?)?;
        let a = a.unwrap_or(1. - b.unwrap_or(0.5));
        let b = b.unwrap_or(1. - a);
        let total = a + b;
        if args.next().is_some() || total <= 0. {
            return None;
        }
        return Some(left.mix(right, b / total).fade(total.min(1.)));
    }
    let [r, g, b, a] = csscolorparser::parse(raw).ok()?.to_array();
    if ![r, g, b, a].into_iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Color::rgba(
        r.clamp(0., 1.),
        g.clamp(0., 1.),
        b.clamp(0., 1.),
        a.clamp(0., 1.),
    ))
}

pub(super) fn paint(raw: &str) -> Option<Paint> {
    themed_paint(raw, false)
}

pub(super) fn themed_paint(raw: &str, dark: bool) -> Option<Paint> {
    let color = |s: &str| themed_color(s, dark);
    if let Some(c) = color(raw) {
        return Some(Paint::Solid(c));
    }
    let mut gradient = None;
    for part in words(raw) {
        if let Some(v) = arg(part, "linear-gradient") {
            gradient = Some((v, false));
            break;
        }
        if let Some(v) = arg(part, "radial-gradient") {
            gradient = Some((v, true));
            break;
        }
        if let Some(c) = color(part) {
            return Some(Paint::Solid(c));
        }
    }
    let (args, radial) = gradient?;
    let mut angle = 180.;
    let mut stops = [(Color::TRANSPARENT, None); 3];
    let mut count = 0;
    let mut center = (0.5, 0.5);
    for (i, term) in split(args, b',').take(16).enumerate() {
        let at = boundary(term, |c| c.is_ascii_whitespace());
        if let Some(c) = color(&term[..at]) {
            stops[count.min(2)] = (c, ratio(term[at..].trim()));
            count += 1;
        } else if i == 0 && radial {
            if let Some((_, pos)) = term.split_once("at ") {
                let mut xy = words(pos);
                center = (
                    ratio(xy.next()?).unwrap_or(0.5),
                    ratio(xy.next()?).unwrap_or(0.5),
                );
            }
        } else if i == 0 {
            angle = match term {
                "to bottom" => 180.,
                "to right" => 90.,
                "to left" => 270.,
                "to top" => 0.,
                "to bottom right" | "to right bottom" => 135.,
                "to bottom left" | "to left bottom" => 225.,
                "to top left" | "to left top" => 315.,
                "to top right" | "to right top" => 45.,
                _ => number(term.strip_suffix("deg")?)?,
            };
        } else {
            return None;
        }
    }
    if count < 2 {
        return None;
    }
    let (c0, c2) = (stops[0].0, stops[(count - 1).min(2)].0);
    let (c1, mid) = if count == 2 {
        (c0.mix(c2, 0.5), 0.5)
    } else {
        (stops[1].0, stops[1].1.unwrap_or(0.5).clamp(0.001, 0.999))
    };
    if radial {
        Some(Paint::Radial {
            cx: center.0,
            cy: center.1,
            rx: 0.71,
            ry: 0.71,
            c0,
            c1,
            c2,
            mid,
            end: 1.,
        })
    } else {
        Some(Paint::Linear {
            angle,
            c0,
            c1,
            c2,
            mid,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_functions_preserve_nested_tokens_and_reject_invalid_arguments() {
        let pair = "light-dark(rgb(1, 2, 3), color-mix(in srgb, white, black))";
        assert_eq!(themed_color(pair, false), Some(Color::rgb_hex(0x010203)));
        assert_eq!(
            themed_color(pair, true),
            Some(Color::rgba(0.5, 0.5, 0.5, 1.))
        );
        assert!(matches!(
            themed_paint("linear-gradient(light-dark(red,blue),white)", true),
            Some(Paint::Linear { c0, .. }) if c0 == Color::rgb_hex(0x0000ff)
        ));
        for bad in [
            "light-dark(red)",
            "light-dark(red,blue,)",
            "light-dark(red,,blue)",
            "light-dark(red,fake)",
            "light-dark(red,blue,green)",
        ] {
            assert_eq!(themed_color(bad, false), None, "{bad}");
        }
        assert!(super::super::conditions::supports(
            "(color:light-dark(white,black))"
        ));
        assert!(!super::super::conditions::supports(
            "(color:light-dark(white,))"
        ));
    }

    #[test]
    fn mixed_colors_use_premultiplied_alpha_and_reject_invalid_weights() {
        assert_eq!(
            color("color-mix(in srgb,#bbb 50%,#fff)"),
            Some(Color::rgb_hex(0xdddddd))
        );
        let blend = color("color-mix(in srgb, rgb(30, 40, 50) 25%, 25% transparent)").unwrap();
        assert!((blend.a - 0.25).abs() < 0.0001);
        assert!((blend.b - 50. / 255.).abs() < 0.0001);
        assert_eq!(
            color("color-mix(in srgb, red, color-mix(in srgb, blue, white))"),
            Some(Color::rgba(0.75, 0.25, 0.5, 1.))
        );
        assert_eq!(
            color("color-mix(in srgb, #fff 75%, #000 75%)"),
            Some(Color::rgba(0.5, 0.5, 0.5, 1.))
        );
        for bad in [
            "color-mix(in srgb, red 0%, blue 0%)",
            "color-mix(in srgb, red -1%, blue)",
            "color-mix(in srgb, red 101%, blue)",
            "color-mix(in srgb, red, blue,)",
            "color-mix(in srgb, red, blue, white)",
            "color-mix(in lab, red, blue)",
            "color-mix(in srgb, red nan%, blue)",
        ] {
            assert!(color(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn modern_units_gradients_and_nonfinite_values() {
        let u = Units {
            em: 14.,
            root: 16.,
            view: Viewport {
                width: 400.,
                height: 850.,
                ..Default::default()
            },
        };
        assert_eq!(u.pixels("calc(100% - 2 * 1rem)"), Some(368.));
        assert_eq!(u.pixels("clamp(24px, 5vw, 32px)"), Some(24.));
        assert_eq!(u.pixels("50dvh"), Some(425.));
        assert_eq!(u.pixels("calc(5px / 0)"), None);
        assert_eq!(u.pixels("NaNpx"), None);
        assert!(matches!(
            paint("linear-gradient(135deg,#f00, rgb(22 33 44) 45%,blue)"),
            Some(Paint::Linear {
                angle: 135.,
                mid: 0.45,
                ..
            })
        ));
        assert_eq!(color("rebeccapurple"), Some(Color::rgb_hex(0x663399)));
        assert_eq!(color("transparent").unwrap().a, 0.);
        assert_eq!(color("rgba(0,30,60,0.3)").unwrap().a, 0.3);
        assert!(u.shadow("0 12px 24px rgba(0, 0, 0, .2)").is_some());
    }
}
