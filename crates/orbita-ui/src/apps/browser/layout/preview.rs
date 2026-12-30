//! Paint a reduced view directly from retained geometry. The overview does
//! not own full-size framebuffers or control media, scripts or form fields.
use super::{Document, Kind, Layout, Paint, Rect, Ui, Vec2};
use crate::apps::browser::{Tab, resources::Surface};
use crate::icons::Icon;

const BOXES: usize = 192;
const RUNS: usize = 144;
const PICTURES: usize = 3;

impl Layout {
    fn preview_scale(&self, doc: &Document, pane: Rect) -> Option<f32> {
        if self.boxes.is_empty()
            || self.boxes.len() != doc.boxes.len()
            || self.width < 1.
            || pane.is_empty()
        {
            return None;
        }
        let scale = (pane.w / self.width).min(1.);
        (scale > 0. && scale.is_finite()).then_some(scale)
    }
}

impl Tab {
    pub(in crate::apps::browser) fn thumbnail(&self, ui: &mut Ui, pane: Rect) -> bool {
        let layout = &self.layout;
        let doc = &self.document;
        let Some(scale) = layout.preview_scale(doc, pane) else {
            return false;
        };
        let visible = pane.h / scale;
        let offset = self.scroll.clamp(0., (layout.height - visible).max(0.));
        let translate = Vec2::new(pane.x, pane.y - offset * scale);
        let map = |rect: Rect| {
            rect.scale_about(Vec2::new(0., 0.), scale)
                .translate(translate)
        };
        let t = ui.theme;
        let canvas = Layout::canvas(doc).and_then(|i| doc.boxes[i].decor.fill);
        if let Some(fill) = canvas {
            ui.p.rect(pane, 0., fill);
        }
        let mut paints = 0;
        let mut runs = RUNS;
        let mut images = PICTURES;
        for index in layout
            .candidates(offset, offset + visible, self.motion.displaced())
            .take(BOXES)
        {
            let item = &doc.boxes[index];
            let geo = &layout.boxes[index];
            let tr = layout.project(&self.motion, index, offset);
            let bounds = map(tr.apply(geo.bounds));
            if bounds.intersect(&pane).is_empty() {
                continue;
            }
            let node = &doc.tree.nodes[item.node];
            let (style, opacity) = self
                .motion
                .paint(index, node.key, item.decor, item.ink.opacity);
            if opacity <= 0.01 {
                continue;
            }
            if let Some(clip) = geo.clip {
                let parent = layout.project(&self.motion, geo.clip_parent, offset);
                ui.push_clip(map(parent.apply(clip)), 0.);
            }
            let factor = scale * tr.scale;
            let radii = style
                .corners
                .resolve(bounds, factor * layout.zoom as f32 / 100.);
            if !matches!(item.kind, Kind::Lines { .. }) {
                ui.p.push_opacity(opacity);
                let fill = style.fill.or_else(|| match item.kind {
                    Kind::Field | Kind::Label => Some(Paint::Solid(t.surface_raised)),
                    Kind::Video => Some(Paint::Solid(crate::Color::BLACK)),
                    _ => None,
                });
                if let Some(fill) = fill {
                    ui.p.rect(bounds, radii, fill);
                    paints += 1;
                }
                if style.border_visible
                    && let Some(edge) = style.border
                {
                    ui.p.stroke_rect(bounds, radii, (factor * geo.border[0]).clamp(0.5, 2.), edge);
                }
                if let Kind::Indicator(indicator) = item.kind {
                    indicator.draw(ui, map(tr.apply(geo.content)), false);
                    paints += 1;
                }
                if images > 0 && matches!(item.kind, Kind::Image | Kind::Video) {
                    let photo = match self.resources.surfaces.get(&node.key) {
                        Some(Surface::Picture(pic)) => Some(pic),
                        _ => self.resources.posters.get(&node.key),
                    };
                    let r = map(tr.apply(geo.content));
                    if let Some(pic) = photo
                        && r.w >= 2.
                        && r.h >= 2.
                    {
                        let (w, h) = pic.dimensions();
                        let k = (r.w / w.max(1) as f32).min(r.h / h.max(1) as f32);
                        let fit = if style.cover {
                            r
                        } else {
                            r.center_box(w as f32 * k, h as f32 * k)
                        };
                        let radius = radii.tl.min(radii.tr).min(radii.bl.min(radii.br));
                        ui.p.bitmap_card(fit, radius, t.surface_raised, || Some(pic.image.clone()));
                        images -= 1;
                        paints += 1;
                    }
                    if matches!(item.kind, Kind::Video) && r.w > 40. && r.h > 32. {
                        ui.p.rect(
                            r.center_box(28., 28.),
                            14.,
                            Paint::Solid(crate::Color::BLACK.fade(0.58)),
                        );
                        ui.icon(Icon::IPlay, r.center_box(14., 14.), crate::Color::WHITE);
                    }
                }
                ui.p.pop_opacity();
            }
            if !matches!(item.kind, Kind::Field) {
                for i in geo.fragments.clone().take(runs) {
                    let Some(f) = layout.fragments.get(i) else {
                        break;
                    };
                    let Some(span) = doc.spans.get(f.span) else {
                        break;
                    };
                    let Some(text) = span.content.get(f.range.clone()) else {
                        break;
                    };
                    let r = map(tr.apply(f.bounds));
                    if r.intersect(&pane).is_empty() {
                        continue;
                    }
                    runs -= 1;
                    paints += 1;
                    let ink = span
                        .style
                        .color
                        .unwrap_or(if span.style.link.is_some() {
                            t.accent_text
                        } else {
                            t.ink
                        })
                        .fade(span.style.opacity);
                    let mut font = f.text;
                    font.size *= factor;
                    font.tracking *= factor;
                    font.line *= factor;
                    if font.size >= 6. && text.len() <= 256 {
                        let r = if span.style.alt_text && f.range.start == 0 {
                            super::alt_icon(ui, r, font.size, font.line, ink)
                        } else {
                            r
                        };
                        ui.p.text(Vec2::new(r.x, r.y), &font, text, ink);
                    } else {
                        let line = r.center_box(r.w, (r.h * 0.43).clamp(0.8, 4.));
                        ui.p.rect(line, 1., Paint::Solid(ink.fade(0.43)));
                    }
                }
            }
            if geo.clip.is_some() {
                ui.pop_clip();
            }
        }
        paints > 0
    }
}
