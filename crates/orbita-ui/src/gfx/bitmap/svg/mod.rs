//! A resource-free, bounded SVG image decoder for icons and page images.
//! The only inputs are the document bytes and explicit rendering options.
//! Internal fragments are resolved by id. No script, DTD, external image,
//! file path, network connection or system font can be requested.
mod geometry;
mod paint;
#[cfg(test)]
mod tests;

use super::BitmapWallpaper;
use alloc::{collections::BTreeMap, vec, vec::Vec};
use geometry::{Canvas, transform};
use paint::Style;
use roxmltree::{Document, Node, ParsingOptions};
use tiny_skia::{Path, Pixmap, Transform};

/// Maximum size of a single SVG source document.
pub const MAX_BYTES: usize = 256 * 1024;
const NODES: usize = 2048;
const SEGMENTS: usize = 8192;
const MAX_SIDE: u32 = 2048;
const MAX_PIXELS: usize = 1536 * 1024;
const DEPTH: u8 = 24;
const PAINT_WORK: usize = 16 * 1024 * 1024;

/// Input context for a vector icon or illustration.
#[derive(Clone, Copy)]
pub struct Options {
    /// Use an explicit output size for icons. Otherwise use intrinsic SVG
    /// dimensions, falling back to the viewBox or a 300 by 150 viewport.
    pub size: Option<(u32, u32)>,
    /// The caller may impose a tighter limit than the decoder's own cap.
    pub pixels: usize,
    /// Use as the value of the SVG currentColor keyword.
    pub ink: crate::Color,
    /// Recognize the optional data-night palette in local Orbita icons.
    pub night: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            size: None,
            pixels: MAX_PIXELS,
            ink: crate::Color::BLACK,
            night: false,
        }
    }
}

type Ids<'a, 's> = BTreeMap<&'a str, Node<'a, 's>>;

fn visible(node: Node<'_, '_>) -> bool {
    property(node, "display") != Some("none")
        && !matches!(property(node, "visibility"), Some("hidden" | "collapse"))
}

fn property<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    if let Some(s) = node.attribute("style").filter(|s| s.len() <= 4096) {
        for entry in s.rsplit(';').take(64) {
            if let Some((k, v)) = entry.split_once(':')
                && k.trim().eq_ignore_ascii_case(name)
            {
                return Some(v.trim());
            }
        }
    }
    node.attribute(name).map(str::trim)
}

fn charge(cost: &mut usize, n: usize) -> Option<()> {
    *cost = cost.checked_sub(n)?;
    Some(())
}

fn area(path: &Path, matrix: Transform, canvas: &Canvas, stroke: f32) -> Option<usize> {
    let b = path.bounds();
    let mut points = [
        tiny_skia::Point::from_xy(b.left(), b.top()),
        tiny_skia::Point::from_xy(b.left(), b.bottom()),
        tiny_skia::Point::from_xy(b.right(), b.top()),
        tiny_skia::Point::from_xy(b.right(), b.bottom()),
    ];
    matrix.map_points(&mut points);
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in points {
        if !p.x.is_finite() || !p.y.is_finite() || p.x.abs() > 1_048_576. || p.y.abs() > 1_048_576.
        {
            return None;
        }
        left = left.min(p.x);
        right = right.max(p.x);
        top = top.min(p.y);
        bottom = bottom.max(p.y);
    }
    let w = ((right + stroke).min(canvas.width as f32) - (left - stroke).max(0.)).max(0.);
    let h = ((bottom + stroke).min(canvas.height as f32) - (top - stroke).max(0.)).max(0.);
    Some((w as usize + 2) * (h as usize + 2))
}

/// Rasterize into premultiplied BGRA, the same format used by native icons.
/// Unsupported passive elements are ignored. If any resource budget is
/// exhausted the caller receives no partial image.
pub fn render(bytes: &[u8], options: Options) -> Option<BitmapWallpaper> {
    render_masked(bytes, options, None)
}

/// An SVG used as a CSS alpha mask takes its final color from the host
/// element. Flatten opacity only after compositing overlapping SVG shapes.
pub(crate) fn render_masked(
    bytes: &[u8],
    options: Options,
    mask: Option<u32>,
) -> Option<BitmapWallpaper> {
    if bytes.len() > MAX_BYTES || options.pixels == 0 {
        return None;
    }
    let text = core::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: NODES as u32,
            entity_resolver: None,
        },
    )
    .ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return None;
    }
    let mut canvas = Canvas::new(root, options)?;
    // Most CSS icon masks use 1em dimensions. Rasterize small ones once
    // at higher resolution. The source and destination budgets still apply.
    if mask.is_some()
        && options.size.is_none()
        && canvas.width.max(canvas.height) <= 32
        && (canvas.width * canvas.height * 9) as usize <= options.pixels
    {
        canvas = Canvas::new(
            root,
            Options {
                size: Some((canvas.width * 3, canvas.height * 3)),
                ..options
            },
        )?;
    }
    let mut ids = Ids::new();
    for el in root.descendants().filter(|n| n.is_element()) {
        if el.attributes().len() > 64 {
            return None;
        }
        if let Some(id) = el
            .attribute("id")
            .filter(|id| !id.is_empty() && id.len() <= 256)
        {
            ids.entry(id).or_insert(el);
        }
    }
    let mut surface = Pixmap::new(canvas.width, canvas.height)?;
    let mut pending = vec![(root, Style::initial(options), canvas.matrix, 0u8)];
    let (mut visits, mut segments, mut work) = (NODES, SEGMENTS, PAINT_WORK);
    let mut painted = false;
    while let Some((node, parent, matrix, depth)) = pending.pop() {
        charge(&mut visits, 1)?;
        if depth > DEPTH {
            return None;
        }
        if !visible(node) {
            continue;
        }
        let style = parent.inherit(node, options.night, canvas);
        if style.opacity <= 0. {
            continue;
        }
        let local = transform(node.attribute("transform"))?;
        let matrix = matrix.pre_concat(local);
        let (sx, sy) = matrix.get_scale();
        if !matrix.is_valid() || sx > 4096. || sy > 4096. {
            return None;
        }
        match node.tag_name().name() {
            "g" | "svg" | "a" | "symbol" => {
                for child in node.children().rev().filter(|n| n.is_element()) {
                    if pending.len() >= NODES {
                        return None;
                    }
                    if child.tag_name().name() != "symbol" {
                        pending.push((child, style, matrix, depth + 1));
                    }
                }
            }
            "use" => {
                let href = node
                    .attribute("href")
                    .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")));
                if let Some(id) = href.and_then(|s| s.strip_prefix('#'))
                    && let Some(&target) = ids.get(id)
                {
                    let x = canvas.x(node, "x", 0.);
                    let y = canvas.y(node, "y", 0.);
                    pending.push((target, style, matrix.pre_translate(x, y), depth + 1));
                }
            }
            "path" | "rect" | "ellipse" | "circle" | "line" | "polygon" | "polyline" => {
                let Some(path) = geometry::shape(node, canvas, &mut segments)? else {
                    continue;
                };
                let stroke_width = style.width * sx.max(sy);
                if stroke_width > 8192. {
                    return None;
                }
                let estimate = area(&path, matrix, &canvas, stroke_width)?;
                if let Some(fill) = style.paint(
                    style.fill,
                    style.fill_alpha,
                    &ids,
                    &path,
                    canvas,
                    options.night,
                ) {
                    charge(&mut work, estimate)?;
                    surface.fill_path(&path, &fill, style.rule, matrix, None);
                    painted = true;
                }
                if style.width > 0.
                    && let Some(stroke) = style.paint(
                        style.stroke,
                        style.stroke_alpha,
                        &ids,
                        &path,
                        canvas,
                        options.night,
                    )
                {
                    charge(&mut work, estimate)?;
                    surface.stroke_path(&path, &stroke, &style.pen(), matrix, None);
                    painted = true;
                }
            }
            _ => {}
        }
    }
    if !painted {
        return None;
    }
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(surface.pixels().len()).ok()?;
    let mut opaque = true;
    if let Some(mask) = mask {
        let [a, r, g, b] = mask.to_be_bytes();
        let mul = |x: u8, y: u8| ((x as u16 * y as u16 + 127) / 255) as u8;
        for c in surface.pixels() {
            let a = mul(a, c.alpha());
            opaque &= a == 255;
            pixels.push(u32::from_be_bytes([a, mul(a, r), mul(a, g), mul(a, b)]));
        }
    } else {
        for c in surface.pixels() {
            opaque &= c.alpha() == 255;
            pixels.push(u32::from_be_bytes([
                c.alpha(),
                c.red(),
                c.green(),
                c.blue(),
            ]));
        }
    }
    Some(BitmapWallpaper {
        width: canvas.width as usize,
        height: canvas.height as usize,
        pixels: pixels.into(),
        opaque,
    })
}
