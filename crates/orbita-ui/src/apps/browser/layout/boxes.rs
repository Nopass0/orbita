//! Build a fresh, temporary Taffy tree only on invalidation. Retain compact
//! final positions and UTF-8 fragment ranges for scrolling and hit testing.
use super::{Document, Fonts, Fragment, Geometry, Problem, Rect, Vec2, flow::Lines};
use crate::apps::browser::document::Kind;
use alloc::vec::Vec;
use taffy::{
    geometry::Size,
    prelude::{AvailableSpace, Display, GridTemplateComponent, TaffyTree},
    style::{RepetitionCount, Style},
};

const MAX_CSS_POSITION: f32 = 4_194_304.;

fn fit_tracks(style: &mut Style, children: usize) {
    for template in [
        &mut style.grid_template_columns,
        &mut style.grid_template_rows,
    ] {
        let fixed = template.len().saturating_sub(1);
        for track in template {
            if let GridTemplateComponent::Repeat(repeat) = track
                && let RepetitionCount::Count(limit) = &mut repeat.count
            {
                let needed = children
                    .saturating_sub(fixed)
                    .div_ceil(repeat.tracks.len().max(1));
                *limit = needed.clamp(1, usize::from(*limit)) as u16;
            }
        }
    }
}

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
    let mut engine = TaffyTree::<(usize, usize)>::new();
    engine.disable_rounding();
    let mut nodes = Vec::with_capacity(doc.boxes.len());
    let mut lines = Lines::new(&doc.spans, fonts)?;
    let mut counts = alloc::vec![0u16;doc.boxes.len()];
    for child in doc.boxes.iter().skip(1) {
        counts[child.parent] += 1;
    }
    for (idx, item) in doc.boxes.iter().enumerate() {
        let mut style = item.layout.clone();
        // Large sparse grids can otherwise allocate a dense cell matrix
        // many times larger than the rendered document.
        if style.display == Display::Grid {
            if item.end - idx > 512 {
                style.display = Display::Block;
            } else {
                fit_tracks(&mut style, usize::from(counts[idx]));
            }
        }
        let id = match item.kind {
            Kind::Lines { first, end } => engine.new_leaf_with_context(style, (first, end)),
            _ => engine.new_leaf(style),
        }
        .map_err(|_| Problem::Limit)?;
        if idx > 0 {
            let parent = nodes[item.parent];
            if counts[item.parent] > 1024 && doc.boxes[item.parent].layout.display == Display::Flex
            {
                return Err(Problem::Limit);
            }
            engine.add_child(parent, id).map_err(|_| Problem::Limit)?;
        }
        nodes.push(id);
    }
    let viewport = Size {
        width: AvailableSpace::Definite(width / scale),
        height: AvailableSpace::Definite(doc.view.height),
    };
    let mut failed = false;
    engine
        .compute_layout_with_measure(nodes[0], viewport, |inputs, _, context, style| {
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
    output.reserve(nodes.len());
    let mut max_height = 0_f32;
    for (i, id) in nodes.into_iter().enumerate() {
        let l = engine.layout(id).map_err(|_| Problem::Limit)?;
        let item = &doc.boxes[i];
        let mut inherited_clip = None;
        let origin = if i == 0 {
            Vec2::ZERO
        } else {
            let parent = &output[item.parent];
            inherited_clip = parent.clip;
            if doc.boxes[item.parent].decor.clip {
                inherited_clip = Some(
                    inherited_clip.map_or(parent.bounds, |clip| clip.intersect(&parent.bounds)),
                );
            }
            Vec2::new(parent.bounds.x / scale, parent.bounds.y / scale)
        };
        let left = origin.x + l.location.x + item.decor.translate[0];
        let top = origin.y + l.location.y + item.decor.translate[1];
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
        max_height = max_height.max(visible.bottom());
        output.push(Geometry {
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
