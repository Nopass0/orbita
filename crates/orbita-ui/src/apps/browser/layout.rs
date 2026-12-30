//! Retained line wrapping. Reflow depends on content, width and zoom only.

pub(super) const MAX_GRID_BOXES: usize = 512;

mod boxes;
mod flow;
mod grid;
mod position;
mod preview;
pub(super) mod symbols;
use super::{
    Problem,
    document::{Document, Kind},
};
use crate::{
    geom::{Rect, Vec2},
    gfx::{Paint, text::Fonts},
    tokens::TextStyle,
    ui::{CursorKind, Ui},
};
use alloc::vec::Vec;
use core::ops::Range;

/// Reserve space in the first fragment, without introducing a character
/// into the entry used for search, copy or page scripts.
fn alt_width(size: f32) -> f32 {
    size * 1.24
}

fn alt_icon(ui: &mut Ui, rect: Rect, size: f32, line: f32, ink: crate::Color) -> Rect {
    if line > 0. && rect.h > line * 1.5 {
        let area = Rect::new(rect.x, rect.y, rect.w, rect.h * 0.5);
        let side = size.min(area.w).min(area.h);
        ui.icon(
            crate::icons::Icon::IImage,
            area.center_box(side, side),
            ink.fade(0.82),
        );
        return area.translate(Vec2::new(0., area.h));
    }
    let advance = alt_width(size).min(rect.w);
    let area = Rect::new(rect.x, rect.y, advance, rect.h);
    let side = (size * 0.92).min(advance).min(rect.h);
    ui.icon(
        crate::icons::Icon::IImage,
        area.center_box(side, side),
        ink.fade(0.82),
    );
    Rect::new(rect.x + advance, rect.y, rect.w - advance, rect.h)
}

pub(super) struct Fragment {
    pub span: usize,
    pub range: Range<usize>,
    pub bounds: Rect,
    text: TextStyle,
}

pub(super) struct Geometry {
    pub anchor: Option<position::Anchor>,
    pub clip_parent: usize,
    pub bounds: Rect,
    pub content: Rect,
    pub border: [f32; 4],
    pub clip: Option<Rect>,
    pub fragments: Range<usize>,
}

// Contiguous groups keep paint order and support reverse hit testing, even
// for grid and flex layouts whose DOM order is not vertically sorted.
struct Band {
    anchored: bool,
    items: Range<usize>,
    top: f32,
    bottom: f32,
}

#[derive(Default)]
pub(super) struct Layout {
    bands: Vec<Band>,
    order: Vec<usize>,
    pub boxes: Vec<Geometry>,
    pub fragments: Vec<Fragment>,
    width: f32,
    zoom: u16,
    pub height: f32,
    effects: bool,
}

impl Layout {
    /// Only real html/body blocks can paint the canvas. A pseudo-element
    /// shares its owner's node and can precede the body in paint order.
    fn canvas(doc: &Document) -> Option<usize> {
        doc.boxes
            .iter()
            .take_while(|b| b.node <= doc.tree.body)
            .position(|item| {
                item.decor.generated == 0
                    && matches!(item.kind, Kind::Box)
                    && matches!(doc.tree.nodes[item.node].tag.as_str(), "body" | "html")
                    && (item.decor.fill.is_some() || item.decor.image != 0)
            })
    }

    pub fn stacking(&self) -> &[usize] {
        &self.order
    }
    fn paint_index(&self, i: usize) -> usize {
        self.order.get(i).copied().unwrap_or(i)
    }
    fn index_bands(&mut self) {
        const GROUP: usize = 24;
        self.bands.clear();
        self.bands.reserve(self.boxes.len().div_ceil(GROUP));
        for first in (0..self.boxes.len()).step_by(GROUP) {
            let mut top = f32::INFINITY;
            let mut bottom = f32::NEG_INFINITY;
            let mut anchored = false;
            let items = first..(first + GROUP).min(self.boxes.len());
            for i in items.clone() {
                let item = &self.boxes[self.paint_index(i)];
                anchored |= item.anchor.is_some();
                top = top.min(item.bounds.y);
                bottom = bottom.max(item.bounds.bottom());
                for f in &self.fragments[item.fragments.clone()] {
                    top = top.min(f.bounds.y);
                    bottom = bottom.max(f.bounds.bottom());
                }
            }
            self.bands.push(Band {
                items,
                top,
                bottom,
                anchored,
            });
        }
    }
    pub fn candidates(
        &self,
        top: f32,
        bottom: f32,
        transformed: bool,
    ) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.bands
            .iter()
            .filter(move |band| {
                transformed || band.anchored || band.bottom >= top && band.top <= bottom
            })
            .flat_map(|band| band.items.clone())
            .map(|i| self.paint_index(i))
    }
    pub fn zoom(&self) -> u16 {
        self.zoom
    }
    pub fn position(&self, doc: &Document, node: usize) -> Option<f32> {
        for (item, g) in doc.boxes.iter().zip(&self.boxes) {
            if item.node == node {
                return Some(g.bounds.y);
            }
            for f in self.fragments[g.fragments.clone()].iter() {
                let target = doc.spans[f.span].style.target;
                if (node..doc.tree.nodes[node].end).contains(&target) {
                    return Some(f.bounds.y);
                }
            }
        }
        None
    }
    pub fn changed(&self, width: f32, zoom: u16) -> bool {
        self.width != width || self.zoom != zoom
    }
    /// A new layout of the same visible document can reuse the output
    /// buffers. Navigation and cold tabs still release them. Also release
    /// a large buffer when a dynamic stylesheet hides most of the page.
    pub fn invalidate(&mut self, doc: &Document) {
        if self.boxes.capacity() > (doc.boxes.len() * 4).max(128)
            || self.fragments.capacity() > (doc.spans.len() * 8).max(256)
        {
            *self = Self::default();
            return;
        }
        self.width = 0.;
        self.zoom = 0;
        self.height = 0.;
        self.effects = false;
        self.boxes.clear();
        self.fragments.clear();
        self.order.clear();
        self.bands.clear();
    }

    pub fn reflow(
        &mut self,
        doc: &Document,
        fonts: &mut Fonts,
        width: f32,
        zoom: u16,
    ) -> Result<(), Problem> {
        if !self.changed(width, zoom) {
            return Ok(());
        }
        let scale = zoom as f32 / 100.;
        self.fragments.clear();
        self.boxes.clear();
        self.bands.clear();
        self.effects = !doc.animations.is_empty()
            || doc.boxes.iter().any(|b| {
                !matches!(b.kind, Kind::Lines { .. })
                    && (b.decor.transition > 0.
                        || b.decor.scale != 1.
                        || b.decor.relative != [0.; 2])
            });
        if !doc.tree.nodes.is_empty() {
            self.height = boxes::reflow(
                doc,
                fonts,
                width,
                scale,
                &mut self.boxes,
                &mut self.fragments,
            )?;
            self.stack(doc);
            self.index_bands();
            self.width = width;
            self.zoom = zoom;
            return Ok(());
        }
        let (mut x, mut y, mut height) = (0., 0., 0.);
        for (idx, span) in doc.spans.iter().enumerate() {
            let mut text = span.style.text;
            text.size *= scale;
            text.line *= scale;
            if let Some(gap) = span.break_before
                && !self.fragments.is_empty()
            {
                y += height + gap * scale;
                height = 0.;
                x = 0.;
            }
            let offsets = fonts.caret_positions(&text, &span.content);
            // Keep a byte cursor beside the glyph cursor. A separate table
            // of (usize, char) for every byte of plain text costs up to 4 MiB.
            let (mut start, mut byte) = (0, 0);
            while byte < span.content.len() {
                let (mut end, mut next) = (start, byte);
                let mut space = None;
                let mut newline = false;
                for ch in span.content[byte..].chars() {
                    if ch == '\n' {
                        newline = true;
                        break;
                    }
                    if offsets[end + 1] - offsets[start] + x > width {
                        if let Some(cut) = space {
                            (end, next) = cut;
                        } else if x > 0. {
                            // Retry this word at the start of the next row.
                            end = start;
                            next = byte;
                        } else if end == start {
                            // Even the first glyph is wider than the viewport.
                            end += 1;
                            next += ch.len_utf8();
                        }
                        break;
                    }
                    end += 1;
                    next += ch.len_utf8();
                    if ch.is_whitespace() {
                        space = Some((end, next));
                    }
                }
                height = height.max(text.line);
                if end > start {
                    let w = offsets[end] - offsets[start];
                    if self.fragments.len() >= 8192 {
                        return Err(Problem::Limit);
                    }
                    self.fragments.push(Fragment {
                        span: idx,
                        range: byte..next,
                        bounds: Rect::new(x, y, w, text.line),
                        text,
                    });
                    x += w;
                }
                start = end + usize::from(newline);
                byte = next + usize::from(newline);
                if next < span.content.len() {
                    y += height;
                    x = 0.;
                    height = 0.;
                }
            }
        }
        self.width = width;
        self.zoom = zoom;
        self.height = y + height;
        Ok(())
    }

    pub fn draw(
        &self,
        cx: &mut crate::apps::AppCx,
        scope: u64,
        doc: &Document,
        resources: &mut super::resources::Resources,
        camera: &super::capture::Bridge,
        forms: &mut super::forms::Forms,
        motion: &mut super::motion::Motion,
        interactive: bool,
        area: Rect,
        offset: f32,
        found: Option<usize>,
    ) -> Option<(crate::Color, crate::Color)> {
        let ui = &mut *cx.ui;
        let mut edges = ui
            .touch
            .then(|| super::phone::Edges::new(area, ui.views.browser.paper.color(ui.theme)));
        let t = ui.theme;
        let delta = Vec2::new(area.x, area.y - offset);
        if self.boxes.is_empty() {
            let start = self
                .fragments
                .partition_point(|f| f.bounds.y < offset - 120.);
            for (i, f) in self.fragments.iter().enumerate().skip(start) {
                let r = f.bounds.translate(delta);
                if r.y >= area.bottom() {
                    break;
                }
                if r.bottom() >= area.y {
                    self.run(ui, doc, i, r, found, motion, None, 1.);
                }
            }
            return None;
        }
        let zoom = self.zoom as f32 / 100.;
        motion.prepare(
            ui,
            doc,
            self,
            zoom,
            self.effects,
            Rect::new(0., offset, area.w, area.h),
        );
        forms.interact(ui, scope, doc, self, motion, area, delta, interactive);
        // A transparent document root propagates the body's background to
        // the canvas, including short pages and the margins around the body.
        let mut tile_budget = 256;
        let canvas = Self::canvas(doc);
        if let Some(i) = canvas {
            let b = &doc.boxes[i];
            if let Some(fill) = motion
                .paint(i, doc.tree.nodes[b.node].key, b.decor, b.ink.opacity)
                .0
                .fill
            {
                ui.p.rect(area, 0., fill);
                if let Some(edges) = &mut edges {
                    edges.cover(area, None, fill, 1.);
                }
            }
            if b.decor.image != 0 {
                resources.draw_background(
                    ui,
                    doc,
                    b.decor.image,
                    area,
                    area,
                    0.,
                    zoom,
                    &mut tile_budget,
                );
            }
        }
        resources.visible_video = None;
        let mut undrawn = resources
            .loaded_movie()
            .map(|(key, _, _)| key)
            .or_else(|| resources.live_key())
            .or_else(|| resources.unloaded_source())
            .filter(|&key| !resources.in_pip(key));
        for index in self.candidates(offset - 12., offset + area.h + 12., motion.displaced()) {
            let item = &doc.boxes[index];
            let geo = &self.boxes[index];
            let ui = &mut *cx.ui;
            let transform = self.project(motion, index, offset);
            let scale = zoom * transform.scale;
            let r = transform.apply(geo.bounds).translate(delta);
            if r.inset(-12.).intersect(&area).is_empty() {
                continue;
            }
            let clip = geo.clip.map(|clip| {
                self.project(motion, geo.clip_parent, offset)
                    .apply(clip)
                    .translate(delta)
            });
            if let Some(clip) = clip {
                ui.push_clip(clip, 0.);
            }
            let (d, opacity) = motion.paint(
                index,
                doc.tree.nodes[item.node].key,
                item.decor,
                item.ink.opacity,
            );
            if !matches!(item.kind, Kind::Lines { .. }) {
                ui.p.push_opacity(opacity);
                let radii = d.corners.resolve(r, scale);
                // Bitmap clips support one circular radius. Never cut off
                // a square corner when the neighboring one is rounded.
                let radius = radii.tl.min(radii.tr).min(radii.bl.min(radii.br));
                if let Some(mut s) = d.shadow {
                    s.dx *= scale;
                    s.dy *= scale;
                    s.blur *= scale;
                    s.spread *= scale;
                    ui.p.shadow(r, radii, s);
                }
                let fill = d.fill.or_else(|| match item.kind {
                    Kind::Field => Some(Paint::Solid(t.surface_base)),
                    Kind::Label => Some(Paint::Solid(t.surface_raised)),
                    _ => None,
                });
                if let Some(paint) = fill
                    && canvas != Some(index)
                {
                    ui.p.rect(r, radii, paint);
                    if matches!(item.kind, Kind::Box)
                        && let Some(edges) = &mut edges
                    {
                        edges.cover(r, clip, paint, opacity);
                    }
                }
                if d.image != 0 && canvas != Some(index) {
                    resources.draw_background(
                        ui,
                        doc,
                        d.image,
                        r,
                        area,
                        radius,
                        scale,
                        &mut tile_budget,
                    );
                }
                if d.border_visible {
                    let [top, right, bottom, left] = geo.border.map(|v| v * transform.scale);
                    let ink = d.border.or(item.ink.color).unwrap_or(t.stroke_subtle);
                    let colors = d.border_colors(ink);
                    if top == right && top == left && top == bottom && colors == [colors[0]; 4] {
                        if top > 0. {
                            ui.p.stroke_rect(r, radii, top, colors[0]);
                        }
                    } else {
                        for (edge, ink) in [
                            Rect::new(r.x, r.y, r.w, top),
                            Rect::new(r.right() - right, r.y, right, r.h),
                            Rect::new(r.x, r.bottom() - bottom, r.w, bottom),
                            Rect::new(r.x, r.y, left, r.h),
                        ]
                        .into_iter()
                        .zip(colors)
                        {
                            if !edge.is_empty() {
                                ui.p.rect(edge, 0., Paint::Solid(ink));
                            }
                        }
                    }
                }
                if let Kind::Indicator(indicator) = item.kind {
                    let bar = transform.apply(geo.content).translate(delta);
                    let visible = bar.intersect(&area);
                    let visible = clip.map_or(visible, |c| visible.intersect(&c));
                    if opacity > 0. && !visible.is_empty() {
                        indicator.draw(ui, bar, true);
                    }
                }
                // Native controls have their own input handlers. Do not let
                // them act on a click already targeting a higher layer.
                let mask = matches!(item.kind, Kind::Field | Kind::Video)
                    && (item.disabled
                        || (ui.hovering(r) && forms.pointer_target != Some(item.node)));
                let held = mask.then(|| ui.hold_input());
                if matches!(item.kind, Kind::Field) {
                    forms.draw(
                        ui,
                        scope,
                        &doc.tree,
                        item,
                        r,
                        transform.apply(geo.content).translate(delta),
                        radii,
                    );
                }
                if matches!(item.kind, Kind::Image | Kind::Video) {
                    if undrawn == Some(doc.tree.nodes[item.node].key)
                        && !r.intersect(&area).is_empty()
                        && geo.clip.is_none_or(|clip| {
                            !self
                                .project(motion, geo.clip_parent, offset)
                                .apply(clip)
                                .translate(delta)
                                .intersect(&area)
                                .intersect(&r)
                                .is_empty()
                        })
                    {
                        if opacity > 0.
                            && !item.disabled
                            && doc.tree.nodes[item.node].tag == "video"
                        {
                            resources.visible_video = undrawn;
                        }
                        resources.show_live(doc.tree.nodes[item.node].key, true);
                        undrawn = None;
                    }
                    if doc.tree.nodes[item.node].tag == "canvas" {
                        if let Some(photo) =
                            resources.canvases.get_mut(&doc.tree.nodes[item.node].key)
                        {
                            let dest = transform.apply(geo.content).translate(delta);
                            let frame = photo.frame(cx.ui);
                            cx.ui
                                .p
                                .bitmap_card(dest, radius, t.surface_raised, || {
                                    Some(frame)
                                });
                        }
                    } else if doc.tree.nodes[item.node].tag != "video"
                        || !camera.draw(
                            cx,
                            doc.tree.nodes[item.node].key,
                            transform.apply(geo.content).translate(delta),
                            radius,
                            d.cover,
                        )
                    {
                        resources.draw_media(
                            cx,
                            scope,
                            doc.tree.nodes[item.node].key,
                            transform.apply(geo.content).translate(delta),
                            radius,
                            d.cover,
                            !interactive || doc.tree.nodes[item.node].has("controls"),
                            doc.tree.nodes[item.node].has("loop"),
                            doc.tree.nodes[item.node].tag == "video"
                                && !doc.tree.nodes[item.node].has("disablepictureinpicture"),
                        );
                    }
                }
                if let Some(held) = held {
                    cx.ui.resume_input(held);
                }
                cx.ui.p.pop_opacity();
            }
            let ui = &mut *cx.ui;
            for i in geo.fragments.clone() {
                let f = &self.fragments[i];
                let r = transform.apply(f.bounds).translate(delta);
                if r.y < area.bottom() && r.bottom() >= area.y {
                    self.run(ui, doc, i, r, found, motion, Some(index), transform.scale);
                }
            }
            if geo.clip.is_some() {
                ui.pop_clip();
            }
        }
        forms.ring(cx.ui, self, motion, offset, delta);
        // Hidden, removed from layout or outside the viewport. In all three
        // cases release its native audio cursor, even in a skipped band.
        if undrawn.is_some() {
            resources.freeze();
        }
        edges.map(|c| c.finish(doc.theme_color))
    }

    fn run(
        &self,
        ui: &mut Ui,
        doc: &Document,
        i: usize,
        r: Rect,
        found: Option<usize>,
        motion: &super::motion::Motion,
        layer: Option<usize>,
        scale: f32,
    ) {
        let t = ui.theme;
        let f = &self.fragments[i];
        let span = &doc.spans[f.span];
        let mut style = span.style;
        if self.effects
            && let Some(index) = layer
        {
            (style.color, style.opacity) = motion.text(index, style.color, style.opacity);
        }
        ui.p.push_opacity(style.opacity);
        if let Some(bg) = style.background {
            ui.p.rect(r, 2., Paint::Solid(bg));
        }
        if found == Some(i) {
            ui.p.rect(r, 3., Paint::Solid(t.selection_bg));
        }
        let mut color = style.color.unwrap_or(t.ink);
        if let Some(target) = style.link {
            color = style.color.unwrap_or(t.accent_text);
            if ui.hovering(r) {
                ui.cursor = CursorKind::Hand;
                color = color.mix(t.ink, 0.24);
                ui.show_tooltip(&doc.links[target], r);
            }
        }
        let r = if style.alt_text && f.range.start == 0 {
            alt_icon(ui, r, f.text.size * scale, f.text.line * scale, color)
        } else {
            r
        };
        if style.underline {
            ui.p.rect(
                Rect::new(r.x, r.bottom() - 2., r.w, 1.),
                0.,
                Paint::Solid(color.fade(0.65)),
            );
        }
        if style.strike {
            ui.p.rect(
                Rect::new(r.x, r.center().y, r.w, 1.),
                0.,
                Paint::Solid(color.fade(0.7)),
            );
        }
        let mut text = f.text;
        text.size *= scale;
        text.line *= scale;
        text.tracking *= scale;
        if let Some(symbol) = style.symbol {
            let size = text.size.min(r.h);
            symbol.paint(ui, r.center_box(size, size), color);
        } else {
            ui.p.text(
                Vec2::new(r.x, r.y),
                &text,
                &span.content[f.range.clone()],
                color,
            );
        }
        ui.p.pop_opacity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn by_id(d: &Document, l: &Layout, id: &str) -> Rect {
        let i = d
            .boxes
            .iter()
            .position(|e| d.tree.nodes[e.node].get("id") == id)
            .unwrap();
        l.boxes[i].bounds
    }

    #[test]
    fn pending_logo_retains_a_legible_label_and_one_link_at_both_sizes() {
        let mut doc = Document::html(
            r#"<style>header{background-color:#0073b7}
            a{color:#006dad;text-decoration:none;background-color:transparent}
            .logo{float:left;max-width:50px;padding:15px 0}
            img{max-width:100%}</style>
            <header><div><a class="logo" href="/"><img id="icon" alt="PyPI"></a></div></header>
            <p><a href="/next"><img alt="Copy" style="background:#fff;color:#036"></a></p>"#,
            true,
        )
        .unwrap();
        let idx = doc.spans.iter().position(|s| s.content == "PyPI").unwrap();
        let logo = &doc.spans[idx];
        assert!(logo.style.alt_text && logo.style.link == Some(0));
        assert!(logo.style.color.unwrap().luma() > 0.8);
        let other = doc.spans.iter().find(|s| s.content == "Copy").unwrap();
        assert_eq!(other.style.color, Some(crate::Color::rgb_hex(0x003366)));
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        for (width, zoom) in [(390., 100), (1100., 125)] {
            layout.reflow(&doc, &mut fonts, width, zoom).unwrap();
            let mut pieces = layout.fragments.iter().filter(|f| f.span == idx);
            let piece = pieces.next().unwrap();
            assert!(pieces.next().is_none());
            assert_eq!(piece.range, 0.."PyPI".len());
            assert!(piece.bounds.w <= 50. * zoom as f32 / 100. + 1.);
            assert!(piece.bounds.h > piece.text.line * 1.5);
        }
        let key = doc
            .tree
            .nodes
            .iter()
            .find(|n| n.get("id") == "icon")
            .unwrap()
            .key;
        doc.resize_media(key, (66, 58));
        assert!(doc.prepare(doc.view).unwrap());
        layout.invalidate(&doc);
        layout.reflow(&doc, &mut fonts, 390., 100).unwrap();
        assert!(doc.spans.iter().all(|s| s.content != "PyPI"));
        let img = by_id(&doc, &layout, "icon");
        assert!((img.w - 50.).abs() < 1. && (img.h - 44.).abs() < 1.);
    }

    #[test]
    fn inline_image_links_wrap_with_distinct_targets_during_partial_delivery() {
        let mut doc = Document::html(
            r#"<style>img{max-width:100%;background-color:white}
            p {margin:0} a {color:#067}</style>
            <p><a href="/one"><img id="one" alt="Version"></a>
            <a href="/two"><img id="two" alt="Supported Versions"></a>
            <a href="/three"><img id="three" alt="Downloads"></a></p>"#,
            true,
        )
        .unwrap();
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        let check = |doc: &Document, layout: &Layout| {
            let first = by_id(doc, layout, "one");
            let second = by_id(doc, layout, "two");
            let third = by_id(doc, layout, "three");
            assert!(first.right() + 6. <= second.x && second.right() + 6. <= third.x);
            assert_eq!(first.y, third.y);
            assert_ne!(first.w, 0.);
        };
        layout.reflow(&doc, &mut fonts, 900., 100).unwrap();
        check(&doc, &layout);
        let labels = doc
            .spans
            .iter()
            .filter(|s| s.style.alt_text)
            .map(|s| (s.content.as_str(), s.style.link))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("Version", Some(0)),
                ("Supported Versions", Some(1)),
                ("Downloads", Some(2))
            ]
        );
        layout.reflow(&doc, &mut fonts, 235., 100).unwrap();
        assert!(by_id(&doc, &layout, "one").bottom() <= by_id(&doc, &layout, "three").y);
        for (id, w) in [("two", 91), ("three", 124), ("one", 87)] {
            let key = doc
                .tree
                .nodes
                .iter()
                .find(|n| n.get("id") == id)
                .unwrap()
                .key;
            doc.resize_media(key, (w, 24));
            assert!(doc.prepare(doc.view).unwrap());
            layout.invalidate(&doc);
            layout.reflow(&doc, &mut fonts, 900., 100).unwrap();
            check(&doc, &layout);
            assert_eq!(by_id(&doc, &layout, id).w, w as f32);
        }
        assert!(doc.spans.iter().all(|span| !span.style.alt_text));
    }

    #[test]
    fn alternate_text_remains_in_prose_and_explicit_image_boxes_keep_their_size() {
        let doc = Document::html(
            r#"<p>Before <img alt="東京"> after</p>
            <p><img id="sized" style="display:block;width:81px;height:32px" alt="Test image"></p>
            <img alt="">"#,
            true,
        )
        .unwrap();
        let mut layout = Layout::default();
        layout.reflow(&doc, &mut Fonts::new(), 560., 100).unwrap();
        let sized = by_id(&doc, &layout, "sized");
        assert_eq!((sized.w, sized.h), (81., 32.));
        let alt = doc.spans.iter().position(|s| s.content == "東京").unwrap();
        assert!(doc.spans[alt].style.alt_text);
        assert_eq!(doc.spans.iter().filter(|s| s.style.alt_text).count(), 2);
        let fragment = |index| {
            layout
                .fragments
                .iter()
                .find(|f| f.span == index)
                .unwrap()
                .bounds
        };
        assert_eq!(fragment(alt - 1).y, fragment(alt + 1).y);
        assert!(fragment(alt).w > alt_width(doc.spans[alt].style.text.size));
    }

    #[test]
    fn repeated_reflow_reuses_buffers_without_stale_geometry_and_resets_on_shrink() {
        let html = alloc::format!("<main>{}</main>", "<p>Ferry</p>".repeat(300));
        let d = Document::html(&html, true).unwrap();
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        layout.reflow(&d, &mut fonts, 390., 100).unwrap();
        let saved = (layout.boxes.as_ptr(), layout.fragments.as_ptr());
        let counts = (layout.boxes.len(), layout.fragments.len());
        assert!(!layout.changed(390., 100));
        layout.invalidate(&d);
        assert!(layout.changed(390., 100));
        assert!(layout.boxes.is_empty() && layout.fragments.is_empty());
        assert!(layout.order.is_empty() && layout.bands.is_empty());
        layout.reflow(&d, &mut fonts, 390., 100).unwrap();
        assert_eq!(counts, (layout.boxes.len(), layout.fragments.len()));
        assert_eq!(saved, (layout.boxes.as_ptr(), layout.fragments.as_ptr()));
        layout.invalidate(&Document::html("<p>Dock</p>", true).unwrap());
        assert_eq!(layout.boxes.capacity(), 0);
        assert_eq!(layout.fragments.capacity(), 0);
    }

    #[test]
    fn generated_root_decoration_never_steals_the_body_canvas() {
        let d = Document::html(
            r#"<style>html::before{content:"";display:block;height:16px;background:red}
            body{background:#010203}</style><p>Harbor</p>"#,
            true,
        )
        .unwrap();
        assert!(d.boxes.iter().any(|e| e.decor.generated == 1));
        let canvas = Layout::canvas(&d).unwrap();
        assert_eq!(d.boxes[canvas].node, d.tree.body);
        assert_eq!(d.boxes[canvas].decor.generated, 0);
    }

    #[test]
    fn scroll_bands_preserve_draw_order_and_reverse_hit_testing_in_long_articles() {
        extern crate std;
        let html = alloc::format!(
            "<style>p{{margin:0;height:42px}}</style>{}",
            "<p>Harbor transit</p>".repeat(384)
        );
        let mut d = Document::html(&html, true).unwrap();
        d.prepare(super::super::css::Viewport {
            width: 390.,
            ..Default::default()
        })
        .unwrap();
        let mut l = Layout::default();
        l.reflow(&d, &mut Fonts::new(), 390., 100).unwrap();
        let count = l.boxes.len();
        assert!(count > 700 && l.height > 14_000.);
        let mut peak = 0;
        for i in 0..240 {
            let y = i as f32 * (l.height - 724.) / 239.;
            let visible = |&i: &usize| {
                let r = l.boxes[i].bounds;
                r.y <= y + 724. && r.bottom() >= y
            };
            let mut all: Vec<_> = (0..count).filter(visible).collect();
            let forward = l.candidates(y, y + 724., false);
            peak = peak.max(l.candidates(y, y + 724., false).count());
            assert_eq!(forward.filter(visible).collect::<Vec<_>>(), all);
            all.reverse();
            assert_eq!(
                l.candidates(y, y + 724., false)
                    .rev()
                    .filter(visible)
                    .collect::<Vec<_>>(),
                all
            );
        }
        assert!(peak < count / 5);
        assert_eq!(l.candidates(0., 724., true).count(), count);
        std::println!("240 scroll positions, {peak}/{count} candidate boxes at peak");
    }

    #[test]
    fn absolute_submit_control_keeps_authored_width_across_breakpoints_and_zoom() {
        let mut doc = Document::html(
            r#"<style>body {margin:0}
         form {position:relative;width:250px}
         input[type=text] {width:100%; padding-right:28px; min-height:40px}
         button {position:absolute;top:0;right:0;width:40px;min-height:40px;border:0}
         @media (max-width:800px) {form {width:100%}}
        </style><form id="form"><input id="entry" type="text" placeholder="Search projects">
        <button id="submit" type="submit">Q</button></form>"#,
            true,
        )
        .unwrap();
        for (width, zoom) in [
            (900., 100),
            (480., 100),
            (480., 125),
            (390., 150),
            (320., 200),
        ] {
            let scale = zoom as f32 / 100.;
            doc.prepare(super::super::css::Viewport {
                width: width / scale,
                coarse: width < 600.,
                ..Default::default()
            })
            .unwrap();
            let mut layout = Layout::default();
            layout.reflow(&doc, &mut Fonts::new(), width, zoom).unwrap();
            let field = doc
                .boxes
                .iter()
                .position(|b| b.kind == Kind::Field)
                .unwrap();
            let submit = by_id(&doc, &layout, "submit");
            let input = layout.boxes[field].bounds;
            assert!((submit.w - 40. * scale).abs() < 0.1);
            assert!((input.right() - submit.right()).abs() < 0.1);
            assert!(submit.h >= 40. * scale);
            assert!(input.w >= width.min(250. * scale) - 0.1);
            assert!(submit.center().x - layout.boxes[field].content.right() >= 8. * scale - 0.1);
        }
    }

    #[test]
    fn fixed_button_centers_its_anonymous_text_inside_asymmetric_padding() {
        let d=Document::html(r#"<button id=jump style="position:fixed;bottom:18px;padding: 10px 14px 6px; width:192px;height:48px">View later stops</button>"#,true).unwrap();
        let mut l = Layout::default();
        for zoom in [100, 125] {
            l.reflow(&d, &mut Fonts::new(), 390., zoom).unwrap();
            let i = d.boxes.iter().position(|b| b.kind == Kind::Label).unwrap();
            assert!(matches!(d.boxes[i + 1].kind, Kind::Lines { .. }));
            let center = l.boxes[i].content.center().y;
            assert!((center - l.boxes[i + 1].bounds.center().y).abs() < 0.5);
            let text = l.boxes[i + 1].fragments.start;
            assert!((center - l.fragments[text].bounds.center().y).abs() < 1.);
        }
    }

    #[test]
    fn auto_fill_uses_the_container_and_adapts_across_zoom() {
        let mut doc = Document::html(
            r#"<style>
        body { margin:0 }
        main { width:100%; max-width:660px; }
        section { display:grid; padding:0 10px; border:1px solid; gap:20px;
            grid-template-columns:repeat(auto-fill,minmax(200px,1fr)); grid-auto-rows:40px; }
        </style><main><section>
            <div id=a></div><div id=b></div><div id=c></div><div id=d></div>
        </section></main>"#,
            true,
        )
        .unwrap();
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        for (width, zoom, columns) in [
            (1100., 100, 2),
            (390., 100, 1),
            (840., 125, 2),
            (650., 150, 1),
            (442., 100, 2),
        ] {
            let scale = zoom as f32 / 100.;
            doc.prepare(super::super::css::Viewport {
                width: width / scale,
                ..Default::default()
            })
            .unwrap();
            layout.reflow(&doc, &mut fonts, width, zoom).unwrap();
            let a = by_id(&doc, &layout, "a");
            let b = by_id(&doc, &layout, "b");
            let c = by_id(&doc, &layout, "c");
            assert!((a.x - 11. * scale).abs() < 0.2);
            let available = (width / scale).min(660.) - 22.;
            if columns == 2 {
                assert_eq!(a.y, b.y);
                assert!((b.x - a.right() - 20. * scale).abs() < 0.2);
                assert!((b.right() - a.x - available * scale).abs() < 0.2);
                assert!((c.y - a.y - 60. * scale).abs() < 0.2);
            } else {
                assert!((a.w - available * scale).abs() < 0.2);
                assert!((b.y - a.y - 60. * scale).abs() < 0.2);
            }
        }
    }

    #[test]
    fn auto_fit_collapses_empty_columns_while_fill_keeps_them() {
        let doc = Document::html(
            r#"<style>
        body{margin:0}
        main{display:grid;gap:10px;max-width:650px;grid-auto-rows:30px}
        #fit {grid-template-columns:repeat(auto-fit,minmax(25%,1fr))}
        #fill{grid-template-columns:repeat(auto-fill,minmax(25%,1fr))}
        #whole{grid-template-columns:repeat(auto-fill,100%)}
        </style><main id=fit><div id=f1></div><div id=f2></div></main>
        <main id=fill><div id=a1></div><div id=a2></div></main>
        <main id=whole><div id=w1></div><div id=w2></div></main>"#,
            true,
        )
        .unwrap();
        let mut layout = Layout::default();
        layout.reflow(&doc, &mut Fonts::new(), 1100., 100).unwrap();
        assert_eq!(by_id(&doc, &layout, "f1").w, 320.);
        assert_eq!(by_id(&doc, &layout, "a1").w, 210.);
        let full = by_id(&doc, &layout, "w1");
        assert_eq!(full.w, 650.);
        assert_eq!(full.bottom() + 10., by_id(&doc, &layout, "w2").y);
    }

    #[test]
    fn named_areas_follow_mobile_queries_instead_of_dom_order() {
        // The narrow variant reserves an empty cell to line up the value
        // with the version above it, as on package provenance pages.
        let mut doc = Document::html(r#"<style>
        body{margin:0}
        @supports (grid-template-areas:"marker version value") and (grid-area:version) {
            main{display:grid;grid-template-columns:24px 84px minmax(0,1fr);
                 grid-template-areas:"marker version value";gap:3px 15px;grid-auto-rows:30px}
            #version{grid-area:version} #value{grid-area:value} #marker{grid-area:marker}
            @media(max-width:600px) {
                main {grid-template-areas:"marker version"". value";grid-template-columns:24px 1fr}
            }
        }
        </style><main><div id=value>abcdef</div><div id=version>2.1</div><div id=marker>+</div></main>"#,true).unwrap();
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        for (width, zoom) in [
            (960., 100),
            (600., 100),
            (720., 125),
            (390., 150),
            (601., 100),
        ] {
            let scale = zoom as f32 / 100.;
            doc.prepare(super::super::css::Viewport {
                width: width / scale,
                coarse: width < 600.,
                ..Default::default()
            })
            .unwrap();
            layout.reflow(&doc, &mut fonts, width, zoom).unwrap();
            let marker = by_id(&doc, &layout, "marker");
            let version = by_id(&doc, &layout, "version");
            let value = by_id(&doc, &layout, "value");
            let fits = |a: f32, b: f32| (a - b).abs() < 0.2;
            assert!(
                fits(marker.x, 0.) && fits(marker.w, 24. * scale),
                "{marker:?}"
            );
            assert!(
                fits(version.x, 39. * scale) && fits(version.y, marker.y),
                "{version:?}"
            );
            if width / scale <= 600. {
                assert!(
                    fits(value.x, version.x) && fits(value.y, version.y + 33. * scale),
                    "{value:?}"
                );
            } else {
                assert!(
                    fits(value.x, version.right() + 15. * scale) && fits(value.y, marker.y),
                    "{value:?}"
                );
            }
            assert!(fits(value.right(), width));
        }
    }

    #[test]
    fn responsive_table_cells_stack_inside_anonymous_row_and_restore_columns() {
        let mut d = Document::html(
            r#"<style>
            body{margin:0} *{box-sizing:border-box}
            .flex{display:flex}
            @media(max-width:800px){
                td, th{display:block;width:100%;padding:2px 0}
                .skip{display:none}
            }
            </style>
            <table><tbody>
              <tr><td id=source><a href="a.tgz">source-v1.0.tar.gz</a></td>
                  <td id=size>142.9 kB</td><th class=skip>Extra</th>
                  <td id=details><button>Details</button></td></tr>
              <tr class=flex><td id=left>Left</td><td id=right>Right</td></tr>
            </tbody></table>"#,
            true,
        )
        .unwrap();
        let mut fonts = Fonts::new();
        let mut layout = Layout::default();
        for (width, zoom) in [(1024., 100), (480., 100), (390., 125), (900., 100)] {
            let css_width = width * 100. / zoom as f32;
            d.prepare(super::super::css::Viewport {
                width: css_width,
                ..Default::default()
            })
            .unwrap();
            layout.reflow(&d, &mut fonts, width, zoom).unwrap();
            let source = by_id(&d, &layout, "source");
            let size = by_id(&d, &layout, "size");
            let details = by_id(&d, &layout, "details");
            if css_width <= 800. {
                assert!((source.w - width).abs() < 0.1, "{source:?}");
                assert!(size.y >= source.bottom() - 0.1);
                assert!(details.y >= size.bottom() - 0.1);
                assert_eq!(source.x, details.x);
            } else {
                assert_eq!(source.y, details.y);
                assert!(size.x >= source.right() - 0.1);
                assert!(details.x >= size.right());
            }
            let left = by_id(&d, &layout, "left");
            let right = by_id(&d, &layout, "right");
            assert_eq!(left.y, right.y);
            assert!(right.x >= left.right() - 0.1);
        }
    }

    #[test]
    fn compact_grid_template_switches_to_implicit_flow() {
        let mut doc = Document::html(
            r#"<style>
        body{margin:0}
        main{display:grid;gap:10px}
        @supports(grid:"header header"40px "panel details" 60px / 100px 1fr) {
          main {grid-template:[top]"header header"40px[mid]"panel details"60px[end]/100px 1fr}
          #head {grid-area:header}
          #data {grid-area:details}
          #side {grid-area:panel}
        }
        @media(max-width:600px) {
          main {grid:auto-flow dense 44px / minmax(0,1fr)}
          #head,#side,#data{grid-area:auto}
        }
        </style><main><div id=head></div><div id=data></div><div id=side></div></main>"#,
            true,
        )
        .unwrap();
        let mut layout = Layout::default();
        let mut fonts = Fonts::new();
        for width in [800., 390., 800.] {
            doc.prepare(super::super::css::Viewport {
                width,
                ..Default::default()
            })
            .unwrap();
            layout.reflow(&doc, &mut fonts, width, 100).unwrap();
            let head = by_id(&doc, &layout, "head");
            let side = by_id(&doc, &layout, "side");
            let data = by_id(&doc, &layout, "data");
            if width > 600. {
                assert_eq!(head, Rect::new(0., 0., width, 40.));
                assert_eq!(side, Rect::new(0., 50., 100., 60.));
                assert_eq!(data, Rect::new(110., 50., width - 110., 60.));
            } else {
                assert_eq!(head, Rect::new(0., 0., width, 44.));
                assert_eq!(data, Rect::new(0., 54., width, 44.));
                assert_eq!(side, Rect::new(0., 108., width, 44.));
            }
        }
    }

    #[test]
    fn named_and_numeric_grid_lines_span_tracks_and_preserve_empty_cells() {
        let d = Document::html(
            r#"<style>
        body{margin:0}
        main {display:grid;grid-template-columns:[left]50px[mid text]1fr[right];
              grid-template-rows:25px 40px 18px;gap:4px}
        #title {grid-area:1 / 1 / 2 / -1}
        #side {grid-row:2/span 2;grid-column:left/mid}
        #body {grid-column:text/right;grid-row:3}
        </style><main><div id=body></div><div id=side></div><div id=title></div></main>"#,
            true,
        )
        .unwrap();
        let mut l = Layout::default();
        l.reflow(&d, &mut Fonts::new(), 390., 100).unwrap();
        assert_eq!(by_id(&d, &l, "title"), Rect::new(0., 0., 390., 25.));
        assert_eq!(by_id(&d, &l, "side"), Rect::new(0., 29., 50., 62.));
        assert_eq!(by_id(&d, &l, "body"), Rect::new(54., 73., 336., 18.));
    }

    #[test]
    fn flex_grid_and_breakpoint_layout_survive_real_fonts_and_zoom() {
        let mut d = Document::html(
            r#"
            <style>
             body{margin:0} *{box-sizing:border-box}
             main{display:flex;gap:12px} section{flex:1;padding:8px;}
             .grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px}
             @media(max-width:440px){main{flex-direction:column} section{flex:auto} }
            </style>
            <main><section id=a>Альфа</section><section id=b>Длинный текст и слова</section></main>
            <div class=grid><p id=c>Gamma</p><p id=d>Delta</p></div>
        "#,
            true,
        )
        .unwrap();
        let mut fonts = Fonts::new();
        let mut l = Layout::default();
        d.prepare(super::super::css::Viewport {
            width: 800.,
            ..Default::default()
        })
        .unwrap();
        l.reflow(&d, &mut fonts, 800., 100).unwrap();
        let (a, b, c, e) = (
            by_id(&d, &l, "a"),
            by_id(&d, &l, "b"),
            by_id(&d, &l, "c"),
            by_id(&d, &l, "d"),
        );
        assert_eq!(a.y, b.y);
        assert!((a.w - 394.).abs() < 0.1, "{a:?}");
        assert!((b.x - a.right() - 12.).abs() < 0.1, "{b:?}");
        assert!((e.x - c.right() - 8.).abs() < 0.1);
        assert!(c.y >= a.bottom());
        d.prepare(super::super::css::Viewport {
            width: 320.,
            ..Default::default()
        })
        .unwrap();
        l.reflow(&d, &mut fonts, 400., 125).unwrap();
        let (a, b) = (by_id(&d, &l, "a"), by_id(&d, &l, "b"));
        assert!(b.y > a.bottom());
        assert_eq!(a.x, b.x);
        assert!((a.w - 400.).abs() < 0.1);
        assert!(
            l.fragments
                .iter()
                .all(|f| f.bounds.bottom() <= l.height + 0.1)
        );
    }

    #[test]
    fn unmodified_pico_container_grid_controls_and_color_modes() {
        const PICO: &str =
            include_str!("../../../../../scripts/fixtures/web/vendor/pico-2.1.1/pico.min.css");
        let html = alloc::format!(
            r#"<style>{PICO}</style><main class=container id=wrap>
            <h1 id=title>Forecast</h1><div class=grid>
            <article id=today>Today</article>
            <article id=later>Tomorrow</article>
            </div><button id=toggle>Change city</button></main>"#
        );
        let mut doc = Document::html(&html, true).unwrap();
        let mut fonts = Fonts::new();
        for (width, dark) in [(390., true), (900., false), (1300., true)] {
            let mut layout = Layout::default();
            doc.prepare(super::super::css::Viewport {
                width,
                dark,
                ..Default::default()
            })
            .unwrap();
            layout.reflow(&doc, &mut fonts, width, 100).unwrap();
            let wrap = by_id(&doc, &layout, "wrap");
            let today = by_id(&doc, &layout, "today");
            let later = by_id(&doc, &layout, "later");
            let button = by_id(&doc, &layout, "toggle");
            let em = if width < 768. {
                16.
            } else if width < 1280. {
                18.
            } else {
                20.
            };
            let expected = if width < 768. {
                390.
            } else if width < 1280. {
                700.
            } else {
                1200.
            };
            assert!(
                (wrap.w - expected).abs() < 0.1 && (wrap.x * 2. + wrap.w - width).abs() < 0.1,
                "width {width}: {wrap:?}"
            );
            assert!(
                button.y >= later.bottom() && button.w > 100. && button.h >= 2. * em,
                "button {button:?}; later {later:?}"
            );
            let heading = doc
                .boxes
                .iter()
                .find(|e| doc.tree.nodes[e.node].get("id") == "title")
                .unwrap();
            assert_eq!(heading.ink.text.size, 2. * em);
            let root = doc.boxes.first().unwrap();
            let Some(Paint::Solid(bg)) = root.decor.fill else {
                panic!("page background missing")
            };
            assert!(
                (bg.r - if dark { 19. / 255. } else { 1. }).abs() < 0.001,
                "dark {dark}: {bg:?}"
            );
            if width < 768. {
                assert!(
                    later.y >= today.bottom() && today.x == later.x,
                    "{today:?} {later:?}"
                );
                assert!(
                    (today.w - (width - 2. * em)).abs() < 0.1,
                    "mobile card {today:?}"
                );
            } else {
                assert!(
                    (today.w * 2. + em - expected).abs() < 0.1,
                    "desktop cards {today:?} {later:?}"
                );
                assert!(today.y == later.y && (later.x - today.right() - em).abs() < 0.1);
            }
        }
    }

    #[test]
    fn intrinsic_image_height_and_following_paragraph_reflow_together() {
        let mut d = Document::html(
            "<body style='margin:0'><img id=img src='/a.png'><div id=caption>Caption</div>",
            true,
        )
        .unwrap();
        let image = d.tree.nodes.iter().find(|n| n.tag == "img").unwrap().key;
        d.resize_media(image, (1024, 512));
        d.prepare(Default::default()).unwrap();
        let mut layout = Layout::default();
        layout.reflow(&d, &mut Fonts::new(), 320., 100).unwrap();
        let pic = by_id(&d, &layout, "img");
        assert_eq!(pic.w, 320.);
        assert!((pic.h - 160.).abs() < 0.1, "{pic:?}");
        assert!(by_id(&d, &layout, "caption").y >= pic.bottom());
    }
}
