//! Long straight edges of solid panels including borders and highlights.
//! During a scale/fade both the body and the screen-space clip may be
//! fractional. Only the source repeats, never the destination pixels.
use super::{
    Atlas, Instance, Kind, Px, Rect, Rows, blend_solid_rows, clip_coverage, draw_sampled, math,
    outside_core, pack, shade, unpack,
};

pub(super) fn paint(
    i: &Instance,
    area: Rect,
    core: Rect,
    target: &mut [u32],
    rows: Rows,
    atlas: &Atlas,
) -> bool {
    if i.params[0] != Kind::Rect as u32 as f32
        || i.grad0[0] != 0.
        || area.w * area.h < 16_384.
        || i.radii != [i.radii[0]; 4]
        || !i.rect.iter().chain(&i.clip).all(|v| v.abs() <= 65_536.)
        || ![i.radii[0], i.extra[0], i.extra[3], i.params[1]]
            .iter()
            .all(|v| (0. ..=65_536.).contains(v))
    {
        return false;
    }

    // For qx <= 0 the SDF is max(qx, qy) - radius. Once qx is
    // sufficiently negative, either qy wins or even the inner stroke
    // has coverage one. Thus coverage depends only on y. The same
    // argument applies to columns, to the clip and to the highlight's
    // shifted mask. Keep two pixels for f32 centre/extent arithmetic.
    let [x, y, w, h] = i.rect;
    let [l, t, r, b] = i.clip;
    let inset = i.radii[0].max(i.params[1]) + 2.;
    let clip = i.extra[0] + 2.;
    let left = math::ceil((x + inset).max(l + clip)).max(core.x);
    let right = math::floor((x + w - inset).min(r - clip)).min(core.right());
    let top = math::ceil((y + inset + i.extra[3]).max(t + clip)).max(core.y);
    let bottom = math::floor((y + h - inset).min(b - clip)).min(core.bottom());
    if right - left < 32. || bottom - top < 16. {
        return false;
    }
    let straight = Rect::new(left, top, right - left, bottom - top);
    let source = |x: usize, y: usize| {
        let px = x as f32 + 0.5;
        let py = y as f32 + 0.5;
        shade(i, &[], atlas, px, py, &|_, _| Px::default()).scale(clip_coverage(i, px, py))
    };

    outside_core(area, core, |edge| {
        let horizontal = edge.w == area.w;
        let span = if horizontal {
            Rect {
                x: straight.x,
                w: straight.w,
                ..edge
            }
        } else {
            Rect {
                y: straight.y,
                h: straight.h,
                ..edge
            }
        };
        outside_core(edge, span, |corner| {
            draw_sampled(i, &[], atlas, corner, target, rows, &|_, _| Px::default());
        });
        let (x0, x1) = (span.x as usize, span.right() as usize);
        let (y0, y1) = (span.y as usize, span.bottom() as usize);
        if horizontal {
            for y in y0..y1 {
                let src = source(x0, y);
                if src.a > 0.0005 {
                    blend_solid_rows(src, Rect::new(span.x, y as f32, span.w, 1.), target, rows);
                }
            }
        } else {
            for x in x0..x1 {
                let src = source(x, y0);
                if src.a > 0.0005 {
                    for y in y0..y1 {
                        let dst = &mut target[rows.at(y) + x];
                        *dst = pack(src.over(unpack(*dst)));
                    }
                }
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::super::{BackdropRows, flat_rect_core, highlight_clear_core};
    use super::*;
    use crate::gfx::Painter;
    use alloc::{vec, vec::Vec};

    #[test]
    fn scaled_window_edges_match_full_sampling_over_live_pixels_in_a_worker_band() {
        let atlas = &Painter::new().fonts.atlas;
        let rows = Rows {
            first: 19,
            stride: 395,
        };
        let area = Rect::new(4., 21., 379., 246.);
        let seed: Vec<_> = (0..rows.stride * 252)
            .map(|x| (x as u32).wrapping_mul(0xa27f_4811))
            .collect();
        for (radius, clip) in [(0., 27.75), (18.5, 0.), (32.43, 21.25)] {
            for (alpha, width, shift) in [
                (0.78, 0., 0.),
                (0., 1.25, 0.),
                (0.27, 4.5, 0.),
                (0.81, 0., 1.5),
            ] {
                let i = Instance {
                    rect: [4.125, 21.75, 378.5, 245.125],
                    radii: [radius; 4],
                    clip: [4.75, 24.875, 377.125, 265.875],
                    color0: [0.07, 0.75, 0.51, alpha],
                    params: [Kind::Rect as u32 as f32, width, 0., 0.],
                    extra: [clip, 0., 0., shift],
                    border: [0.71, 0.59, 0.28, 0.79],
                    ..Default::default()
                };
                let mut got = seed.clone();
                let mut want = seed.clone();
                let core = if shift > 0. {
                    highlight_clear_core(&i, area)
                } else {
                    flat_rect_core(&i, area)
                }
                .unwrap();
                assert!(paint(&i, area, core, &mut got, rows, atlas));
                outside_core(area, core, |edge| {
                    draw_sampled(&i, &[], atlas, edge, &mut want, rows, &|_, _| Px::default());
                });
                assert!(
                    got == want,
                    "r={radius} clip={clip} width={width} shift={shift}"
                );
                let mut different = i;
                different.radii[1] += 0.5;
                assert!(!paint(&different, area, core, &mut got, rows, atlas));
                assert!(got == want);
            }
        }
    }

    #[test]
    fn expanded_backdrop_preserves_every_fraction_and_clamped_tail() {
        let source: Vec<_> = (0u32..62).map(|i| i.wrapping_mul(0x09fe_73b1)).collect();
        for start in [0, 1, 2, 3, 4, 15, 27, 193, 241, 390] {
            for len in [15, 16, 65, 126, 255] {
                let mut got = vec![Px::default(); len];
                let mut want = got.clone();
                BackdropRows::expand(&source, start, &mut got);
                BackdropRows::expand_slow(&source, start, &mut want);
                assert_eq!(got, want, "start {start} width {len}");
            }
        }
    }
}
