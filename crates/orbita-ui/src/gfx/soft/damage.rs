//! Small edits to a stable display list. A changed slot can be compared
//! directly when neither key crosses between the two lists. Insertions,
//! removals, moves and larger updates use the general count and order diff.
use super::{Frame, HashMap, Instance, Kind, Rect, Vec, add_damage, inst_hash, math};

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub count: u32,
    pub bounds: Rect,
    // Clipping and (x + width) - x both lose bits needed to reproduce
    // the previous command key. Zero excludes image fallback instances.
    pub width: f32,
}

pub(super) fn sparse(
    frame: &Frame,
    cached: Option<(usize, usize)>,
    before: &[u64],
    after: &[u64],
    prev: &HashMap<u64, Entry>,
    cur: &HashMap<u64, Entry>,
) -> Option<Vec<Rect>> {
    if before.len() != after.len() {
        return None;
    }
    // Up to two areas per edit within add_damage's twelve-rectangle limit.
    // Avoid allocating even a temporary list on a miss or unchanged frame.
    let mut pairs = [(Rect::ZERO, Rect::ZERO); 6];
    let mut count = 0;
    for (slot, (&old, &new)) in before.iter().zip(after).enumerate() {
        if old == new {
            continue;
        }
        let pair = pairs.get_mut(count)?;
        if prev.contains_key(&new) || cur.contains_key(&old) {
            return None;
        }
        let a = prev[&old];
        let b = cur[&new];
        let offset = match cached {
            Some((start, end)) if slot >= start => end.checked_sub(start)?,
            _ => 0,
        };
        let inst = frame.instances.get(slot + offset)?;
        *pair = resized_edges(inst, old, a, b).unwrap_or((b.bounds, a.bounds));
        count += 1;
    }
    // Preserve normal insertion order for neighbouring glyphs.
    let mut damage = Vec::new();
    for &(first, _) in &pairs[..count] {
        add_damage(&mut damage, first);
    }
    for &(_, second) in &pairs[..count] {
        add_damage(&mut damage, second);
    }
    Some(damage)
}

fn resized_edges(inst: &Instance, old: u64, a: Entry, b: Entry) -> Option<(Rect, Rect)> {
    let [x, _, width, height] = inst.rect;
    let radius = inst.radii[0];
    if inst.params[0] != Kind::Rect as u32 as f32
        || inst.params[1] != 0.
        || inst.grad0[0] != 0.
        || inst.extra[3] != 0.
        || inst.radii != [radius; 4]
        || a.width == b.width
        || !(a.width > 0. && b.width > 0. && height > 0.)
        || !(radius >= 0. && 2. * radius <= height.min(width).min(a.width))
        || a.width > 65_536.
        || !inst
            .rect
            .iter()
            .chain(&inst.clip)
            .all(|v| v.abs() <= 65_536.)
    {
        return None;
    }
    // In the common straight section qx of sd_round_rect stays negative.
    // Its distance either depends only on y or coverage is already one.
    // Keep BOTH ends: changing the centre in f32 can change coverage even
    // at the stationary left arc. Two pixels cover arithmetic and AA.
    let left = math::ceil(x + radius + 2.);
    let right = math::floor(x + width.min(a.width) - radius - 2.);
    if right - left < 32. {
        return None;
    }
    // Require the same paint, position, clip and all other fields. Keep
    // the real keys and full bounds in the scene and worker layer caches.
    let mut prior = *inst;
    prior.rect[2] = a.width;
    if inst_hash(&prior, &[]) != old {
        return None;
    }
    let area = a.bounds.union(&b.bounds);
    let start = right.max(area.x);
    Some((
        Rect::new(area.x, area.y, left.min(area.right()) - area.x, area.h),
        Rect::new(start, area.y, area.right() - start, area.h),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color, Vec2,
        gfx::{Paint, Painter, soft::SoftRenderer},
        tokens::text,
    };
    use alloc::vec;

    #[test]
    fn fractional_progress_and_labels_match_a_full_render_at_each_step() {
        let (w, h, stride) = (488, 128, 497);
        for scale in [1., 1.5] {
            let mut painter = Painter::new();
            let mut renderer = SoftRenderer::new(w, h);
            let mut actual = vec![7; stride * h as usize];
            let mut expected = actual.clone();
            for (step, width) in [201.359, 202.17, 203.24, 201.15, 201.15]
                .into_iter()
                .enumerate()
            {
                painter.begin_frame(w, h, scale, Color::BLACK);
                painter.begin_cached(1);
                painter.rect(painter.screen, 0., Paint::Solid(Color::rgb_hex(0x234251)));
                painter.end_cached();
                painter.push_clip(Rect::new(12.25, 2.75, 294., 76.), 5.75);
                let (percent, time) = if step < 2 {
                    ("70%", "00:04")
                } else {
                    ("71%", "00:05")
                };
                painter.text(Vec2::new(254., 8.), &text::BODY_MD, percent, Color::WHITE);
                let line = Rect::new(21.375, 40.25, 284., 21. * 0.34);
                let radius = line.h * 0.5;
                painter.rect(line, radius, Paint::Solid(Color::WHITE.with_alpha(0.3)));
                painter.rect(
                    Rect { w: width, ..line },
                    radius,
                    Paint::Solid(Color::rgba(0.1, 0.6, 0.85, 0.87)),
                );
                painter.text(Vec2::new(252., 55.), &text::BODY_MD, time, Color::WHITE);
                painter.pop_clip();
                painter.end_frame();
                let (frame, atlas) = (painter.frame(), &painter.fonts.atlas);
                let dirty = renderer.render(frame, atlas, &mut actual, stride);
                SoftRenderer::new(w, h).render(frame, atlas, &mut expected, stride);
                let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
                assert_eq!(mismatch, None, "scale={scale} step={step} damage={dirty:?}");
                assert_eq!(dirty.is_empty(), step == 4);
                if step > 0 {
                    let middle = Vec2::new(105. * scale, 44. * scale);
                    assert!(
                        dirty.iter().all(|d| !d.contains(middle)),
                        "damage={dirty:?}"
                    );
                }
                if step == 1 || step == 3 {
                    let pixels: f32 = dirty.iter().map(|r| r.w * r.h).sum();
                    assert!(
                        pixels < width * line.h * scale * scale * 0.25,
                        "damage={dirty:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn changed_paint_clip_or_stacking_order_repaints_the_middle() {
        let mut painter = Painter::new();
        let mut renderer = SoftRenderer::new(256, 32);
        let mut actual = vec![0; 256 * 32];
        let mut expected = actual.clone();
        for step in 0..4 {
            painter.begin_frame(256, 32, 1., Color::BLACK);
            let overlay = |p: &mut Painter| {
                p.rect(
                    Rect::new(36., 10., 20., 13.),
                    2.,
                    Paint::Solid(Color::WHITE.with_alpha(0.6)),
                );
            };
            if step == 3 {
                overlay(&mut painter);
            }
            let x = if step < 2 { 0. } else { 28. };
            painter.push_clip(Rect::new(x, 0., 220., 32.), 0.);
            let fill = if step == 0 {
                Color::WHITE
            } else {
                Color::rgb_hex(0x2277af)
            };
            painter.rect(
                Rect::new(5.25, 10., 208.5 + step as f32, 11.),
                5.,
                Paint::Solid(fill),
            );
            painter.pop_clip();
            if step != 3 {
                overlay(&mut painter);
            }
            painter.end_frame();
            let (frame, atlas) = (painter.frame(), &painter.fonts.atlas);
            let dirty = renderer.render(frame, atlas, &mut actual, 256);
            SoftRenderer::new(256, 32).render(frame, atlas, &mut expected, 256);
            assert!(actual == expected, "step={step} damage={dirty:?}");
            assert!(dirty.iter().any(|d| d.contains(Vec2::new(45., 15.))));
        }
    }
}
