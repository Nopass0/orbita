//! Build a fresh, temporary Taffy tree only on invalidation. Retain compact
//! final positions and UTF-8 fragment ranges for scrolling and hit testing.
use super::{
    Document, Fonts, Fragment, Geometry, Problem, Rect, Vec2,
    flow::Lines,
    grid::Plan,
    position::{self, Anchor},
};
use crate::apps::browser::{css::Placement, document::Kind};
use alloc::vec::Vec;
use taffy::{
    geometry::Size,
    prelude::{AvailableSpace, Display, TaffyTree, auto, length},
    style::Style,
};

const MAX_CSS_POSITION: f32 = 4_194_304.;

pub(super) fn reflow(
    doc: &Document,
    fonts: &mut Fonts,
    width: f32,
    scale: f32,
    output: &mut Vec<Geometry>,
    fragments: &mut Vec<Fragment>,
) -> Result<f32, Problem> {
    if doc.boxes.is_empty() {
        return Ok(0.);
    }
    // Every retained box maps to one temporary node. Out-of-flow
    // viewport children may need one extra synthetic root. Avoid growing
    // and copying the layout engine's style and cache slabs repeatedly.
    let mut engine = TaffyTree::<(usize, usize)>::with_capacity(doc.boxes.len() + 1);
    engine.disable_rounding();
    let mut nodes = Vec::with_capacity(doc.boxes.len());
    let mut lines = Lines::new(&doc.spans, fonts)?;
    let mut counts = alloc::vec![0u16;doc.boxes.len()];
    let parents = (0..doc.boxes.len())
        .map(|i| position::container(doc, i))
        .collect::<Vec<_>>();
    for &parent in parents.iter().flatten() {
        counts[parent] += 1;
    }
    let mut viewport_children = Vec::new();
    let mut adaptive = Vec::new();
    for (idx, item) in doc.boxes.iter().enumerate() {
        let mut style = item.layout.clone();
        if matches!(item.decor.position, Placement::Static | Placement::Sticky) {
            // Sticky constraints apply only to the scrolled projection. Taffy
            // must reserve the unshifted position in normal flow.
            style.inset = auto();
        }
        // Large sparse grids can otherwise allocate a dense cell matrix
        // many times larger than the rendered document.
        if style.display == Display::Grid {
            if item.end - idx > super::MAX_GRID_BOXES {
                style.display = Display::Block;
            } else {
                let plan = Plan::for_box(
                    &style,
                    usize::from(counts[idx]),
                    width / scale,
                    doc.view.height,
                );
                if plan.adaptive() {
                    plan.apply(&mut style);
                    adaptive.push((idx, plan));
                }
            }
        }
        let id = match item.kind {
            Kind::Lines { first, end } => engine.new_leaf_with_context(style, (first, end)),
            _ => engine.new_leaf(style),
        }
        .map_err(|_| Problem::Limit)?;
        if let Some(parent_index) = parents[idx] {
            let parent = nodes[parent_index];
            if counts[parent_index] > 1024
                && doc.boxes[parent_index].layout.display == Display::Flex
            {
                return Err(Problem::Limit);
            }
            engine.add_child(parent, id).map_err(|_| Problem::Limit)?;
        } else {
            viewport_children.push(id);
        }
        nodes.push(id);
    }
    let root = if viewport_children.len() == 1 {
        nodes[0]
    } else {
        let frame = Style {
            size: Size {
                width: length(width / scale),
                height: length(doc.view.height),
            },
            display: Display::Block,
            ..Style::default()
        };
        engine
            .new_with_children(frame, &viewport_children)
            .map_err(|_| Problem::Limit)?
    };
    let viewport = Size {
        width: AvailableSpace::Definite(width / scale),
        height: AvailableSpace::Definite(doc.view.height),
    };
    // One bounded correction for all adaptive containers. Taffy reuses
    // unchanged nodes. Ordinary layouts never enter the second pass.
    for initial in [true, false] {
        let mut failed = false;
        engine
            .compute_layout_with_measure(root, viewport, |inputs, _, context, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.,
                    |known, available| {
                        let Some(&(first, end)) = context.as_deref() else {
                            return Size::ZERO;
                        };
                        if failed {
                            return Size::ZERO;
                        }
                        match lines.measure(first..end, known, available) {
                            Ok(size) => size,
                            Err(_) => {
                                failed = true;
                                Size::ZERO
                            }
                        }
                    },
                )
            })
            .map_err(|_| Problem::Limit)?;
        if failed {
            return Err(Problem::Limit);
        }
        if !initial || adaptive.is_empty() {
            break;
        }
        let mut corrected = false;
        for &(idx, estimate) in &adaptive {
            let id = nodes[idx];
            let l = engine.layout(id).map_err(|_| Problem::Limit)?;
            let count = Plan::for_box(
                &doc.boxes[idx].layout,
                usize::from(counts[idx]),
                l.content_box_width(),
                l.content_box_height(),
            );
            if count != estimate {
                let mut style = engine.style(id).map_err(|_| Problem::Limit)?.clone();
                count.apply(&mut style);
                engine.set_style(id, style).map_err(|_| Problem::Limit)?;
                corrected = true;
            }
        }
        if !corrected {
            break;
        }
    }
    output.reserve(nodes.len());
    fragments.reserve(doc.spans.len());
    let mut max_height = 0_f32;
    for (i, id) in nodes.into_iter().enumerate() {
        let l = engine.layout(id).map_err(|_| Problem::Limit)?;
        let item = &doc.boxes[i];
        let mut inherited_clip = None;
        let mut anchor = None;
        let origin = if let Some(p) = parents[i] {
            let parent = &output[p];
            anchor = parent.anchor;
            inherited_clip = parent.clip;
            if doc.boxes[p].decor.clip {
                inherited_clip = Some(
                    inherited_clip.map_or(parent.bounds, |clip| clip.intersect(&parent.bounds)),
                );
            }
            Vec2::new(parent.bounds.x / scale, parent.bounds.y / scale)
        } else {
            if i != 0 && item.decor.position == Placement::Fixed {
                anchor = Some(Anchor::FIXED);
            }
            Vec2::ZERO
        };
        let left = origin.x + l.location.x + item.decor.translate[0];
        let mut top = origin.y + l.location.y + item.decor.translate[1];
        // Native HTML buttons center their anonymous text container in
        // the available content box. Flex/grid buttons use authored
        // alignment, and wrapped text may need all of the available space.
        if matches!(item.kind, Kind::Lines { .. })
            && let Some(p) = parents[i]
            && counts[p] == 1
            && doc.boxes[p].kind == Kind::Label
            && doc.boxes[p].layout.display == Display::Block
        {
            let content = output[p].content;
            if content.h > l.size.height * scale {
                top = content.center().y / scale - l.size.height * 0.5 + item.decor.translate[1];
            }
        }
        if ![left, top, l.size.width, l.size.height]
            .into_iter()
            .all(|n| n.is_finite() && n.abs() <= MAX_CSS_POSITION)
        {
            return Err(Problem::Limit);
        }
        let bounds = Rect::new(
            left * scale,
            top * scale,
            l.size.width * scale,
            l.size.height * scale,
        );
        let content = Rect::new(
            left + l.border.left + l.padding.left,
            top + l.border.top + l.padding.top,
            l.content_box_width().max(0.),
            l.content_box_height().max(0.),
        );
        let first = fragments.len();
        if let Kind::Lines { first, end } = item.kind {
            lines.compose(first..end, content, scale, fragments)?;
        }
        let border =
            [l.border.top, l.border.right, l.border.bottom, l.border.left].map(|v| v * scale);
        let visible = inherited_clip.map_or(bounds, |r| r.intersect(&bounds));
        if anchor.is_none()
            && item.decor.position == Placement::Sticky
            && let Some(parent) = parents[i]
        {
            anchor = Anchor::sticky(doc, i, bounds, output[parent].content, scale);
        }
        if !anchor.is_some_and(Anchor::fixed) {
            max_height = max_height.max(visible.bottom());
        }
        output.push(Geometry {
            anchor,
            clip_parent: parents[i].unwrap_or(0),
            bounds,
            content: Rect::new(
                content.x * scale,
                content.y * scale,
                content.w * scale,
                content.h * scale,
            ),
            border,
            clip: inherited_clip,
            fragments: first..fragments.len(),
        });
    }
    Ok(max_height)
}
