//! A computed bitmap layer plus an optional gradient on top. Store one
//! source string per distinct URL, never one copy per matching element.
use super::{
    Units,
    syntax::{arg, split, words},
    values::{ratio, themed_color, themed_paint},
};
use crate::{Color, geom::Rect, gfx::Paint, math};
use alloc::{format, string::String, vec::Vec};
use orbita_web::Address;

const MAX_URLS: usize = 32;
const MAX_LAYERS: usize = 1024;
const NORMALIZED: usize = 96 * 1024;

/// Only simple quoted and unquoted CSS URL tokens are accepted. A URL is
/// an image request, not an anchor, a file path or an internal command.
fn token(raw: &str) -> Option<&str> {
    let text = arg(raw, "url").or_else(|| arg(raw, "URL"))?;
    let name = if text.starts_with(['"', '\'']) {
        let quote = text.chars().next()?;
        let value = text[1..].strip_suffix(quote)?;
        // Generated SVGs commonly put single-quoted attributes inside a
        // double-quoted URL. Never relax quoting rules for HTTP addresses.
        if inline_svg(value) && !value.contains([quote, '\\']) && !value.contains(char::is_control)
        {
            return Some(value);
        }
        value
    } else {
        if text.contains(char::is_whitespace) {
            return None;
        }
        text
    };
    (!name.is_empty()
        && !name.starts_with('#')
        && !name.contains(['"', '\'', '\\'])
        && !name.contains(char::is_control))
    .then_some(name)
}

fn inline_svg(value: &str) -> bool {
    value.split_once(',').is_some_and(|(head, body)| {
        !body.is_empty()
            && matches!(
                head,
                "data:image/svg+xml"
                    | "data:image/svg+xml;utf8"
                    | "data:image/svg+xml;charset=utf-8"
                    | "data:image/svg+xml;base64"
            )
    })
}

pub(super) fn mask_url(raw: &str) -> Option<&str> {
    let mut fields = words(raw);
    let url = token(fields.next()?)?;
    if !inline_svg(url) || fields.any(|s| !matches!(s, "no-repeat" | "center")) {
        return None;
    }
    Some(url)
}

fn find(raw: &str) -> Option<(&str, &str)> {
    for layer in split(raw, b',').take(3) {
        for part in split(layer, b'/').take(2) {
            for word in words(part).take(16) {
                if let Some(url) = token(word) {
                    return Some((word, url));
                }
            }
        }
    }
    None
}

pub(super) fn recognized(value: &str) -> bool {
    find(value).is_some()
}

/// Freeze paths when compiling a downloaded stylesheet. Unlike inline CSS,
/// relative URLs are based on the *final* location of that file or @import.
/// Never let a rejected reference fall back to the document's address.
pub(super) fn normalize(value: &str, base: Option<&Address>, bytes: &mut usize) -> Option<String> {
    let Some(base) = base else {
        return Some(value.into());
    };
    if !value.contains("url(") && !value.contains("URL(") {
        return Some(value.into());
    }
    let (word, raw) = find(value)?;
    if raw.starts_with("data:image/") {
        return Some(value.into());
    }
    let url = base.resolve(raw)?;
    let (before, after) = value.split_once(word)?;
    let result = format!("{before}url(\"{}\"){after}", url.as_str());
    let extra = result.len().saturating_sub(value.len());
    if result.len() > super::VALUE || *bytes + extra > NORMALIZED {
        return None;
    }
    *bytes += extra;
    Some(result)
}

#[derive(Clone, Copy, Debug)]
enum Offset {
    Fraction(f32),
    Pixels(f32),
}

impl Default for Offset {
    fn default() -> Self {
        Self::Fraction(0.)
    }
}

impl Offset {
    fn parse(raw: &str, u: Units) -> Option<Self> {
        if let Some(n) = ratio(raw) {
            Some(Self::Fraction(n))
        } else {
            u.pixels(raw).map(Self::Pixels)
        }
    }
    fn value(self, base: f32, scale: f32) -> f32 {
        match self {
            Self::Fraction(f) => f * base,
            Self::Pixels(p) => p * scale,
        }
    }
}

#[derive(Default, Clone, Copy, Debug)]
enum Size {
    #[default]
    Natural,
    Stretch,
    Cover,
    Contain,
    Width(Offset),
    Height(Offset),
}

#[derive(Default, Clone, Copy)]
pub(in crate::apps::browser) struct Layer {
    pub url: u8,
    pub overlay: Option<Paint>,
    position: [Offset; 2],
    size: Size,
    once: [bool; 2],
}

impl Layer {
    fn repeat(&mut self, raw: &str) -> bool {
        self.once = match raw {
            "no-repeat" => [true, true],
            "repeat" => [false, false],
            "repeat-x" | "repeat no-repeat" => [false, true],
            "repeat-y" | "no-repeat repeat" => [true, false],
            _ => return false,
        };
        true
    }
    fn position(&mut self, raw: &str, u: Units) {
        let mut values = words(raw);
        let Some(first) = values.next() else { return };
        let next = values.next().unwrap_or("center");
        if values.next().is_some() {
            return;
        }
        let (x, y) = if matches!(first, "top" | "bottom") || matches!(next, "left" | "right") {
            (next, first)
        } else {
            (first, next)
        };
        let part = |word, lo, hi| {
            if word == lo {
                Some(Offset::Fraction(0.))
            } else if word == hi {
                Some(Offset::Fraction(1.))
            } else if word == "center" {
                Some(Offset::Fraction(0.5))
            } else {
                Offset::parse(word, u)
            }
        };
        if let (Some(x), Some(y)) = (part(x, "left", "right"), part(y, "top", "bottom")) {
            self.position = [x, y];
        }
    }
    fn size(&mut self, raw: &str, u: Units) {
        let mut values = words(raw);
        let first = values.next();
        let second = values.next();
        if values.next().is_some() {
            return;
        }
        self.size = match (first, second) {
            (Some("100%"), Some("100%")) => Size::Stretch,
            (Some("cover"), None) => Size::Cover,
            (Some("contain"), None) => Size::Contain,
            (Some("auto"), None | Some("auto")) => Size::Natural,
            (Some("auto"), Some(y)) => match Offset::parse(y, u) {
                Some(h) => Size::Height(h),
                None => return,
            },
            (Some(x), None | Some("auto")) => match Offset::parse(x, u) {
                Some(w) => Size::Width(w),
                None => return,
            },
            _ => return,
        }
    }

    /// Enumerate only visible tiles. Both loops count integers so a tiny
    /// step or a giant off-screen origin cannot stall rendering.
    pub fn tiles(
        self,
        area: Rect,
        viewport: Rect,
        image: (usize, usize),
        scale: f32,
        budget: &mut usize,
        mut draw: impl FnMut(Rect),
    ) {
        let visible = area.intersect(&viewport);
        if visible.is_empty() || *budget == 0 {
            return;
        }
        let w = image.0 as f32;
        let h = image.1 as f32;
        let k = match self.size {
            Size::Stretch => 1.,
            Size::Natural => scale,
            Size::Cover => (area.w / w).max(area.h / h),
            Size::Contain => (area.w / w).min(area.h / h),
            Size::Width(v) => v.value(area.w, scale) / w,
            Size::Height(v) => v.value(area.h, scale) / h,
        };
        let (w, h) = if matches!(self.size, Size::Stretch) {
            (area.w, area.h)
        } else {
            (w * k, h * k)
        };
        if !(1.0..=8192.).contains(&w) || !(1.0..=8192.).contains(&h) {
            return;
        }
        let axis = |i: usize, origin: f32, length: f32, begin: f32, end: f32, n: f32| {
            let pos = origin + self.position[i].value(length - n, scale);
            if self.once[i] {
                return (pos, usize::from(pos + n > begin && pos < end));
            }
            let start = pos + math::floor((begin - pos) / n) * n;
            (start, math::ceil((end - start) / n) as usize)
        };
        let (x, cols) = axis(0, area.x, area.w, visible.x, visible.right(), w);
        let (y, rows) = axis(1, area.y, area.h, visible.y, visible.bottom(), h);
        if cols == 0 || rows == 0 {
            return;
        }
        let amount = cols.saturating_mul(rows).min(*budget);
        *budget -= amount;
        for i in 0..amount {
            draw(Rect::new(
                x + (i % cols) as f32 * w,
                y + (i / cols) as f32 * h,
                w,
                h,
            ));
        }
    }
}

#[derive(Default)]
enum Mask {
    #[default]
    None,
    Unsupported,
    Local(String),
    Resolved(u32),
}

#[derive(Default)]
pub(in crate::apps::browser) struct Background {
    pub src: String,
    layer: Layer,
    current_color: bool,
    mask: Mask,
    stretch: bool,
}
impl Background {
    /// Resolve currentColor after the cascade, even when color is declared
    /// later. A mask with no supported image stays transparent. Never use
    /// an unsupported mask as a normal background URL or a solid tile.
    pub fn finish(&mut self, ink: Color, fill: &mut Option<Paint>) {
        if self.current_color {
            *fill = Some(Paint::Solid(ink));
        }
        if matches!(self.mask, Mask::None) {
            return;
        }
        self.src.clear();
        let color = fill.replace(Paint::Solid(Color::TRANSPARENT));
        let (Mask::Local(url), Some(Paint::Solid(color))) = (&mut self.mask, color) else {
            return;
        };
        if color.a == 0. {
            return;
        }
        self.src = core::mem::take(url);
        self.mask = Mask::Resolved(color.to_bgra_u32());
        self.layer = Layer {
            once: [true, true],
            position: [Offset::Fraction(0.5); 2],
            size: if self.stretch {
                Size::Stretch
            } else {
                Size::Contain
            },
            ..Default::default()
        };
    }

    pub(super) fn apply(&mut self, name: &str, raw: &str, u: Units, fill: &mut Option<Paint>) {
        match name {
            "mask" | "-webkit-mask" | "mask-image" | "-webkit-mask-image" => {
                if matches!(name, "mask" | "-webkit-mask") {
                    self.stretch = false;
                }
                self.mask = match raw {
                    "none" | "initial" | "unset" => Mask::None,
                    _ => mask_url(raw).map_or(Mask::Unsupported, |url| Mask::Local(url.into())),
                };
            }
            "mask-size" | "-webkit-mask-size" => {
                self.stretch = matches!(raw, "100% 100%" | "100%");
            }
            "background" | "background-color" if raw.eq_ignore_ascii_case("currentcolor") => {
                self.current_color = true;
                if name == "background" {
                    self.src.clear();
                    self.layer = Default::default();
                }
            }
            "background-size" => self.layer.size(raw, u),
            "background-repeat" => {
                self.layer.repeat(raw);
            }
            "background-position" => self.layer.position(raw, u),
            "background-position-x" => {
                let mut layer = self.layer;
                layer.position(raw, u);
                self.layer.position[0] = layer.position[0];
            }
            "background-position-y" => {
                self.layer.position[1] = match raw {
                    "top" => Offset::Fraction(0.),
                    "center" => Offset::Fraction(0.5),
                    "bottom" => Offset::Fraction(1.),
                    _ => Offset::parse(raw, u).unwrap_or(self.layer.position[1]),
                };
            }
            "background-color" => {
                if let Some(c) = themed_color(raw, u.view.dark) {
                    self.current_color = false;
                    *fill = Some(Paint::Solid(c))
                }
            }
            "background" | "background-image" => {
                let shorthand = name == "background";
                if raw == "none" || shorthand && matches!(raw, "0 0" | "0% 0%") {
                    self.src.clear();
                    self.layer.overlay = None;
                    if shorthand {
                        self.layer = Default::default();
                        self.current_color = false;
                        // Explicitly cancel the native button surface.
                        *fill = Some(Paint::Solid(Color::TRANSPARENT));
                    } else if !matches!(fill, Some(Paint::Solid(_))) {
                        *fill = None;
                    }
                    return;
                }
                let Some((_, src)) = find(raw) else {
                    if let Some(p) = themed_paint(raw, u.view.dark) {
                        self.src.clear();
                        self.layer.overlay = None;
                        if shorthand {
                            self.layer = Default::default();
                        }
                        self.current_color = false;
                        *fill = Some(p)
                    }
                    return;
                };
                if shorthand {
                    self.layer = Default::default();
                    self.current_color = false;
                    *fill = None;
                }
                self.src = src.into();
                self.layer.overlay = None;
                for part in split(raw, b',').take(3) {
                    if find(part).is_some() {
                        if shorthand {
                            self.geometry(part, u, fill)
                        }
                        break;
                    }
                    self.layer.overlay = themed_paint(part, u.view.dark);
                }
            }
            _ => {}
        }
    }

    fn geometry(&mut self, part: &str, u: Units, fill: &mut Option<Paint>) {
        let mut groups = split(part, b'/');
        for axis in 0..2 {
            let Some(group) = groups.next() else { break };
            let mut fields = String::new();
            for word in words(group).take(16) {
                if token(word).is_some() || self.layer.repeat(word) {
                    continue;
                }
                if let Some(c) = themed_color(word, u.view.dark) {
                    *fill = Some(Paint::Solid(c));
                    continue;
                }
                if matches!(
                    word,
                    "padding-box" | "content-box" | "border-box" | "scroll" | "fixed" | "local"
                ) {
                    continue;
                }
                if !fields.is_empty() {
                    fields.push(' ')
                }
                fields.push_str(word);
            }
            if !fields.is_empty() {
                if axis == 0 {
                    self.layer.position(&fields, u)
                } else {
                    self.layer.size(&fields, u)
                }
            }
        }
    }
}

#[derive(Default)]
pub(in crate::apps::browser) struct Registry {
    pub pending: bool,
    // Masks with the same SVG and different colors own distinct surfaces.
    pub urls: Vec<(String, Option<u32>)>,
    pub keys: Vec<Option<u32>>,
    layers: Vec<Layer>,
}
impl Registry {
    pub fn insert(&mut self, mut bg: Background) -> u16 {
        if bg.src.is_empty() || self.layers.len() >= MAX_LAYERS {
            return 0;
        }
        let color = match bg.mask {
            Mask::Resolved(color) => Some(color),
            _ => None,
        };
        let source = (bg.src, color);
        let id = if let Some(i) = self.urls.iter().position(|entry| *entry == source) {
            i
        } else {
            if self.urls.len() >= MAX_URLS {
                return 0;
            }
            self.urls.push(source);
            self.urls.len() - 1
        };
        bg.layer.url = id as u8;
        self.layers.push(bg.layer);
        self.layers.len() as u16
    }
    pub fn lookup(&self, index: u16) -> Option<(Layer, Option<u32>)> {
        let layer = *self.layers.get(index.checked_sub(1)? as usize)?;
        Some((layer, self.keys.get(layer.url as usize).copied().flatten()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    fn units() -> Units {
        Units {
            em: 16.,
            root: 16.,
            view: Default::default(),
        }
    }
    fn pattern(s: &str) -> (Layer, Option<Paint>) {
        let mut b = Background::default();
        let mut fallback = None;
        b.apply("background", s, units(), &mut fallback);
        assert_eq!(b.src, "cover.png");
        (b.layer, fallback)
    }
    fn tiles(layer: Layer, box_: Rect) -> Vec<[i32; 4]> {
        let mut out = Vec::new();
        layer.tiles(box_, box_, (100, 50), 1., &mut 256, |r| {
            out.push([r.x as i32, r.y as i32, r.w as i32, r.h as i32])
        });
        out
    }
    #[test]
    fn alignment_scaling_and_repeat_follow_free_space_and_tile_budget() {
        let area = Rect::new(0., 0., 220., 120.);
        let (layer, fallback) = pattern("#112233 url('cover.png') right bottom/contain no-repeat");
        assert!(matches!(fallback, Some(Paint::Solid(_))));
        assert_eq!(tiles(layer, area), [[0, 10, 220, 110]]);
        let (layer, _) =
            pattern("linear-gradient(#0008,transparent), url(cover.png) center / cover no-repeat");
        assert!(layer.overlay.is_some());
        assert_eq!(tiles(layer, area), [[-10, 0, 240, 120]]);
        let (layer, _) = pattern("url(cover.png) 25% 10px/50px auto no-repeat");
        assert_eq!(tiles(layer, area), [[42, 10, 50, 25]]);
        let (layer, _) = pattern("url(cover.png) bottom left/auto 2em repeat-x");
        assert_eq!(
            tiles(layer, area),
            [
                [0, 88, 64, 32],
                [64, 88, 64, 32],
                [128, 88, 64, 32],
                [192, 88, 64, 32]
            ]
        );
        let (layer, _) = pattern("url(cover.png) 50% 50% / 2px repeat");
        let mut visible = vec![];
        let mut budget = 7;
        layer.tiles(
            Rect::new(0., -120000., 10000., 180000.),
            area,
            (100, 50),
            1.,
            &mut budget,
            |r| visible.push(r.y),
        );
        assert_eq!(budget, 0);
        assert_eq!(visible.len(), 7);
        assert!(visible.iter().all(|n| (-1.0..=0.).contains(n)));
    }

    #[test]
    fn external_declarations_use_the_final_asset_directory_with_a_shared_expansion_cap() {
        let base = Address::parse("https://assets.example.org/css/themes/style.css").unwrap();
        let mut bytes = 0;
        let raw = "url('../art/pier.svg?v=3') right center / contain no-repeat";
        assert_eq!(
            normalize(raw, Some(&base), &mut bytes).as_deref(),
            Some(
                r#"url("https://assets.example.org/css/art/pier.svg?v=3") right center / contain no-repeat"#
            )
        );
        for text in [
            "url(file:///data)",
            "url(javascript:alert())",
            "url(https://password@foo.net/a)",
            "url(#id)",
        ] {
            assert!(normalize(text, Some(&base), &mut bytes).is_none());
        }
        assert!(normalize(raw, Some(&base), &mut NORMALIZED.clone()).is_none());
    }
}
