//! Split damage only when a single opaque frame can hide a large area.
//! The four possible strips retain all lower layers, including the window
//! shadow and the antialiased corners. Never assume an icon is opaque.
use super::{Frame, Rect};
use crate::math;

/// A surface can change independently of all draws above it or all
/// draws below it. If both sides changed, conservatively replay it all.
/// The caller has already checked that both keys occur only once.
pub(super) fn same_layer(before: &[u64], old: u64, after: &[u64], new: u64) -> bool {
    let Some(a) = before.iter().position(|&id| id == old) else { return false };
    let Some(b) = after.iter().position(|&id| id == new) else { return false };
    before[..a] == after[..b] || before[a + 1..] == after[b + 1..]
}

pub(super) fn patches(frame: &Frame, dirty: Rect) -> impl Iterator<Item = (Rect, Option<usize>)> {
    let mut pieces = [(dirty, None); 5];
    let mut len = 1;
    if dirty.w >= 96.
        && dirty.h >= 4.
        && [dirty.x, dirty.y, dirty.w, dirty.h]
            .iter()
            .all(|&v| v >= 0. && v <= 65536. && v == v as i32 as f32)
    {
        for photo in frame.previews.iter().rev() {
            if photo.stream.is_none() || photo.radius != 0 || !photo.image.opaque {
                continue;
            }
            let [x, y, w, h] = photo.card;
            if !(96..=8192).contains(&w)
                || !(1..=8192).contains(&h)
                || x.unsigned_abs() > 32768
                || y.unsigned_abs() > 32768
            {
                continue;
            }
            let Some(instance) = frame.instances.get(photo.position) else {
                continue;
            };
            if instance.color0[3] != 1.
                || frame.batches.iter().any(|b| {
                    b.cache_key != 0 && (b.start as usize..b.end as usize).contains(&photo.position)
                })
            {
                continue;
            }
            let [l, t, r, b] = instance.clip;
            let radius = instance.extra[0];
            if ![l, t, r, b, radius].into_iter().all(|v| v.abs() <= 65536.) || radius < 0. {
                continue;
            }
            // Pick the largest fully covered strip *within this worker's
            // rows*. In the centre of a rounded frame that is a horizontal
            // strip. At its top and bottom the previously skipped vertical
            // strip avoids re-composing the background below every pixel
            // between the corners. Keep one pixel for antialiasing.
            let border = if radius > 0. { 1. } else { 0. };
            let area = |dx: f32, dy: f32| {
                let left = (x as f32).max(math::ceil(l + dx + border));
                let right = ((x + w) as f32).min(math::floor(r - dx - border));
                let top = (y as f32).max(math::ceil(t + dy + border));
                let bottom = ((y + h) as f32).min(math::floor(b - dy - border));
                dirty.intersect(&Rect::new(left, top, right - left, bottom - top))
            };
            let mut visible = area(0., radius);
            if radius > 0. && visible.h < dirty.h {
                let vertical = area(radius, 0.);
                if vertical.w >= 96. && vertical.w * vertical.h > visible.w * visible.h {
                    visible = vertical;
                }
            }
            if visible.w < 96. || visible.w * visible.h < 2048. {
                continue;
            }
            pieces[0] = (visible, Some(photo.position));
            let spans = [
                Rect::new(dirty.x, dirty.y, dirty.w, visible.y - dirty.y),
                Rect::new(
                    dirty.x,
                    visible.bottom(),
                    dirty.w,
                    dirty.bottom() - visible.bottom(),
                ),
                Rect::new(dirty.x, visible.y, visible.x - dirty.x, visible.h),
                Rect::new(
                    visible.right(),
                    visible.y,
                    dirty.right() - visible.right(),
                    visible.h,
                ),
            ];
            for rect in spans {
                if !rect.is_empty() {
                    pieces[len] = (rect, None);
                    len += 1;
                }
            }
            break;
        }
    }
    pieces.into_iter().take(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{
        Paint, Painter, Shadow,
        soft::{RasterScratch, SoftRenderer},
    };
    use crate::{
        Color,
        shell::{Wallpaper, wallpaper::PreviewCache},
    };
    use alloc::{vec, vec::Vec};

    fn scene(p: &mut Painter, opacity: f32, radius: f32, corner: f32, seq: usize) {
        let mut cache = PreviewCache::default();
        let image = cache.get(Wallpaper::Alpine).unwrap().clone();
        p.begin_frame(896, 540, 1., Color::rgb_hex(0x0e265f));
        let area = Rect::new(43.25, 46., 808., 456.);
        p.rect(
            p.screen,
            0.,
            Paint::linear(112., Color::WHITE, Color::rgb_hex(0xc2a415)),
        );
        p.shadow(
            area,
            16.,
            Shadow::new(2., 10., 25., 2., Color::BLACK.fade(0.5)),
        );
        p.push_clip(area, radius);
        p.rect(area, corner, Paint::Solid(Color::BLACK));
        p.push_opacity(opacity);
        p.media_frame(1, area.inset(-9.25), seq, &image);
        p.pop_opacity();
        p.rect(
            Rect::new(340., 456., 202., 40.),
            19.,
            Paint::Solid(Color::WHITE.fade(0.39)),
        );
        p.pop_clip();
        p.end_frame();
    }

    #[test]
    fn strips_reproduce_full_scene_across_disjoint_workers() {
        let mut p = Painter::new();
        let stride = 906;
        let mut reference = vec![0xff5ab156; stride * 540];
        let mut actual = reference.clone();
        let mut renderer = SoftRenderer::new(896, 540);
        let mut plain = SoftRenderer::new(896, 540);
        for (i, (opacity, radius, corner)) in [
            (1., 0., 0.),
            (1., 17.65, 14.),
            (0.78, 17.65, 14.),
            (1., 6., 2.),
        ]
        .into_iter()
        .enumerate()
        {
            scene(&mut p, opacity, radius, corner, i);
            let frame = p.frame();
            let mut all = frame.clone();
            assert_eq!(
                patches(frame, p.screen).any(|(_, media)| media.is_some()),
                opacity == 1.
            );
            all.previews[0].stream = None;
            plain.render(&all, &p.fonts.atlas, &mut reference, stride);
            let damage = renderer.plan(frame, &p.fonts.atlas, |_| {});
            for (j, pixels) in actual.chunks_mut(stride * 47).enumerate() {
                renderer.compose_rows(
                    frame,
                    &p.fonts.atlas,
                    &damage,
                    j * 47,
                    pixels,
                    stride,
                    &mut RasterScratch::default(),
                );
            }
            if let Some(at) = actual.iter().zip(&reference).position(|(a, b)| a != b) {
                panic!(
                    "sample {i} mismatch at {}, {}: {:08x} != {:08x}",
                    at % stride,
                    at / stride,
                    actual[at],
                    reference[at]
                );
            }
        }
    }

    #[test]
    fn rounded_edge_workers_skip_opaque_centre_but_preserve_the_corners() {
        let mut painter = Painter::new();
        scene(&mut painter, 1., 17.65, 14., 1);
        let frame = painter.frame();
        for top in [46., 490.] {
            let dirty = Rect::new(41., top, 814., 12.);
            let mut tiles = patches(frame, dirty);
            let (centre, stream) = tiles.next().unwrap();
            assert!(stream.is_some());
            assert_eq!(centre.x, 62.);
            assert_eq!(centre.right(), 832.);
            assert_eq!(centre.h, 11.);
            assert!(tiles.all(|(_, stream)| stream.is_none()));
        }
    }

    #[test]
    #[ignore = "paired release benchmark for opaque media occlusion"]
    fn media_composition_timing() {
        extern crate std;
        let mut p = Painter::new();
        scene(&mut p, 1., 18., 16., 0);
        let mut frame = p.frame().clone();
        let mut renderer = SoftRenderer::new(896, 540);
        renderer.plan(&frame, &p.fonts.atlas, |_| {});
        let mut scratch = RasterScratch::default();
        let mut target = vec![0; 896 * 540];
        let mut reference = Vec::new();
        let mut samples = [[0u128; 21]; 2];
        let damage = [Rect::new(42., 45., 811., 458.)];
        for i in 0..21 {
            for mode in [i % 2, 1 - i % 2] {
                frame.previews[0].stream = (mode == 1).then_some(1);
                let start = std::time::Instant::now();
                renderer.compose_rows(
                    &frame,
                    &p.fonts.atlas,
                    &damage,
                    0,
                    &mut target,
                    896,
                    &mut scratch,
                );
                samples[mode][i] = start.elapsed().as_nanos();
                if reference.is_empty() {
                    reference = target.clone();
                }
                assert!(target == reference);
            }
        }
        for (mode, times) in samples.iter_mut().enumerate() {
            times.sort_unstable();
            std::println!(
                "compose 896x540 occlusion={mode} p50={} p95={} ns",
                times[10],
                times[19]
            );
        }
    }
}
