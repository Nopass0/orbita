//! Occlusion is safe in the software backend because its backdrop samples
//! the immutable, blurred wallpaper. Hardware destination-dependent filters
//! cannot use this shortcut. Each worker owns one bounded patch of a pane.
//! Never cache application content, edges, previews or partial opacity.
use super::{Destination, Frame, Instance, Kind, Rect, Vec, sd_round_rect};
use core::sync::atomic::{AtomicUsize, Ordering};

// Workers can outlive a renderer, including a prepared wallpaper swap. Even
// reseeding a static batch with the same external key must invalidate them.
pub(super) fn next_generation() -> usize {
    static LAST: AtomicUsize = AtomicUsize::new(1);
    LAST.fetch_add(1, Ordering::Relaxed)
}

fn flat(inst: &Instance) -> bool {
    inst.params[0] == Kind::Rect as u32 as f32
        && inst.grad0[0] == 0.
        && inst.params[1] == 0.
        && inst.extra[3] == 0.
        && inst.color0.iter().all(|v| (0.0..=1.0).contains(v))
}

// Keep the candidate list small even when rendering paragraphs of text or
// hundreds of buttons. A miss never changes the result.
pub(super) fn candidate(inst: &Instance) -> bool {
    let [_, _, w, h] = inst.rect;
    w >= 96.
        && h >= 40.
        && inst.color0[3] == 1.
        && (flat(inst)
            || inst.params[0] == Kind::Backdrop as u32 as f32 && inst.extra[1].is_finite())
}

pub(super) struct Cover {
    pub first: usize,
}

fn includes(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

/// Require two full pixels of margin even on fractional clips. Rounded
/// rectangles with a uniform radius are convex. Proving coverage at the
/// four extreme points for the largest radius also proves it for each
/// smaller radius of the actual shape. Reject malformed or oversize radii.
fn inside(area: Rect, rect: [f32; 4], radii: [f32; 4]) -> bool {
    let [x, y, w, h] = rect;
    if !(area.x >= x + 2.
        && area.y >= y + 2.
        && area.right() <= x + w - 2.
        && area.bottom() <= y + h - 2.)
        || !rect.iter().all(|v| v.abs() <= 65536.)
        || !radii.iter().all(|&r| r >= 0. && 2. * r <= w.min(h))
    {
        return false;
    }
    let r = radii.into_iter().fold(0f32, f32::max);
    if r == 0. {
        return true;
    }
    let corners = [
        (area.x, area.y),
        (area.right(), area.y),
        (area.x, area.bottom()),
        (area.right(), area.bottom()),
    ];
    corners
        .iter()
        .all(|&(px, py)| sd_round_rect(px, py, rect, [r; 4]) <= -1.5)
}

pub(super) fn find(frame: &Frame, candidates: &[usize], area: Rect) -> Option<Cover> {
    if ![area.x, area.y, area.w, area.h]
        .iter()
        .all(|v| v.is_finite() && *v == *v as usize as f32)
    {
        return None;
    }
    candidates.iter().rev().copied().find_map(|first| {
        let inst = &frame.instances[first];
        let [l, t, r, b] = inst.clip;
        if !inside(area, inst.rect, inst.radii)
            || !inside(area, [l, t, r - l, b - t], [inst.extra[0]; 4])
        {
            return None;
        }
        Some(Cover { first })
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    source: usize,
    saturation: f32,
    fill: [f32; 4],
    noise: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Span {
    pub key: Key,
    pub end: usize,
}

impl Cover {
    // A matching stack is fully opaque at all pixels of this patch.
    // There is no text, shadow or interactive content in this range.
    pub fn material(
        &self,
        frame: &Frame,
        source: usize,
        cached: Option<(usize, usize)>,
    ) -> Option<Span> {
        let back = &frame.instances[self.first];
        if back.params[0] != Kind::Backdrop as u32 as f32 || source == 0 {
            return None;
        }
        let same = |next: &Instance| {
            next.rect == back.rect
                && next.radii == back.radii
                && next.clip == back.clip
                && next.extra[0] == back.extra[0]
        };
        let fill = frame
            .instances
            .get(self.first + 1)
            .filter(|i| flat(i) && same(i))?;
        let mut end = self.first + 2;
        let mut noise = 0.;
        if let Some(effect) = frame.instances.get(end)
            && effect.params[0] == Kind::Noise as u32 as f32
            && same(effect)
        {
            noise = effect.params[2];
            end += 1;
        }
        if cached.is_some_and(|(a, b)| a < end && b > self.first)
            || frame
                .previews
                .iter()
                .any(|photo| (self.first..end).contains(&photo.position))
        {
            return None;
        }
        Some(Span {
            key: Key {
                source,
                saturation: back.extra[1],
                fill: fill.color0,
                noise,
            },
            end,
        })
    }
}

pub(super) fn worth_saving(r: Rect, width: u32, height: usize) -> bool {
    let budget = (width as usize).saturating_mul(height) / 2;
    // 2 MiB per worker at most and at most half of the associated band.
    let pixels = (r.w as usize).saturating_mul(r.h as usize);
    (4096..=budget.min(512 * 1024)).contains(&pixels)
}

#[derive(Default)]
pub(super) struct Patch {
    key: Option<Key>,
    rect: Rect,
    data: Vec<u32>,
}

impl Patch {
    pub fn restore(&self, key: Key, r: Rect, out: &mut impl Destination, stride: usize) -> bool {
        if self.key != Some(key) || !includes(self.rect, r) {
            return false;
        }
        let delta_x = (r.x - self.rect.x) as usize;
        let delta_y = (r.y - self.rect.y) as usize;
        let w = r.w as usize;
        for y in 0..r.h as usize {
            let src = (delta_y + y) * self.rect.w as usize + delta_x;
            let dst = (r.y as usize + y) * stride + r.x as usize;
            out[dst..dst + w].copy_from_slice(&self.data[src..src + w]);
        }
        true
    }

    pub fn remember(&mut self, key: Key, r: Rect, out: &impl Destination, stride: usize) {
        let w = r.w as usize;
        let h = r.h as usize;
        self.key = None;
        self.data.clear();
        if self.data.try_reserve_exact(w * h).is_err() {
            return;
        }
        for y in 0..h {
            let src = (r.y as usize + y) * stride + r.x as usize;
            self.data.extend_from_slice(&out[src..src + w]);
        }
        self.rect = r;
        self.key = Some(key);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{RasterScratch, SoftRenderer};
    use super::*;
    use crate::{
        Color,
        gfx::{GlassStyle, Paint, Painter},
    };
    use alloc::vec;

    fn frame(p: &mut Painter, key: u32, alpha: f32, tint: Color, noise: f32, saturate: f32) {
        p.begin_frame(368, 240, 1., Color::BLACK);
        p.begin_cached(key);
        p.rect(
            p.screen,
            0.,
            Paint::linear(65., Color::WHITE, Color::rgb_hex(0x1823CA)),
        );
        p.end_cached();
        p.rect(
            Rect::new(12., 18., 306., 180.),
            10.,
            Paint::Solid(Color::rgb_hex(0xBA7822)),
        );
        p.push_clip(Rect::new(20.5, 26.75, 282., 196.), 25.);
        p.push_opacity(alpha);
        p.glass(
            Rect::new(21.25, 30.8, 290., 200.),
            22.,
            &GlassStyle {
                fill: tint,
                noise,
                highlight: Color::WHITE.with_alpha(0.18),
                border: Color::WHITE.with_alpha(0.26),
                blur: 20.,
                saturate,
            },
            &[],
        );
        p.pop_opacity();
        p.pop_clip();
        p.rect(
            Rect::new(73., 48., 36., 20.),
            3.,
            Paint::Solid(Color::rgb_hex(0xBBDEFF)),
        );
        p.end_frame();
    }

    #[test]
    fn nested_materials_cache_only_underlay_and_match_unpruned_composition() {
        let mut p = Painter::new();
        let mut renderer = SoftRenderer::new(368, 240);
        let mut scratch = RasterScratch::default();
        let r = Rect::new(41., 48., 173., 86.);
        let color = Color::rgb_hex(0x1c3357).with_alpha(0.72);
        let mut known = None;
        for (i, (wallpaper, alpha, tint, noise, sat, region)) in [
            (2, 1., color, 0.03, 1.24, r),
            (2, 1., color, 0.03, 1.24, r.inset(7.)),
            (2, 1., color, 0.07, 1.24, r),
            (2, 1., color, 0.07, 0.94, r),
            (2, 1., Color::WHITE.with_alpha(0.9), 0.07, 0.94, r),
            (4, 1., color, 0., 1.24, r),
            (4, 0.98, color, 0.03, 1.24, r),
            (4, 1., color, 0.03, 1.24, Rect::new(22., 32., 185., 91.)),
            (4, 1., Color::WHITE, 0.03, 1.24, r),
            (4, 1., color, 0.03, 1.24, r),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut p, wallpaper, alpha, tint, noise, sat);
            let f = p.frame();
            let a = &p.fonts.atlas;
            renderer.plan(f, a, |_| {});
            let stride = 373;
            let mut got = vec![0x5555_5555; stride * 160];
            let mut expected = got.clone();
            let cover = find(f, &renderer.covers, region);
            if alpha == 1. && region.x >= 41. {
                assert!(cover.is_some());
            }
            renderer.compose_rows(f, a, &[region], 16, &mut got, stride, &mut scratch);
            if i == 0 {
                assert_eq!(scratch.material.rect, r);
                assert!(scratch.material.data.len() > 4096);
                known = scratch.material.key;
            } else if i == 1 {
                assert_eq!(
                    scratch.material.rect, r,
                    "the smaller patch should be a hit"
                );
                assert!(scratch.material.key == known);
            } else if (2..=5).contains(&i) {
                assert!(scratch.material.key != known);
                known = scratch.material.key;
            }
            renderer.covers.clear();
            renderer.compose_rows(
                f,
                a,
                &[region],
                16,
                &mut expected,
                stride,
                &mut RasterScratch::default(),
            );
            if let Some(k) = expected.iter().zip(&got).position(|(a, b)| a != b) {
                panic!(
                    "round={i} at ({}, {}) expected {:08x} got {:08x}",
                    k % stride,
                    k / stride + 16,
                    expected[k],
                    got[k]
                );
            }
        }
        let last = scratch.material.key.unwrap();
        renderer.seed_static_cache(4, vec![0xff44_5566; 368 * 240]);
        assert_ne!(renderer.background_generation, last.source);
    }

    #[test]
    fn partial_opacity_edges_missing_wallpaper_and_image_fallback_are_not_cached() {
        let mut p = Painter::new();
        let mut r = SoftRenderer::new(368, 240);
        let mut pixels = vec![0; 368 * 240];
        frame(&mut p, 7, 0.64, Color::WHITE.with_alpha(0.8), 0.04, 1.);
        r.render(p.frame(), &p.fonts.atlas, &mut pixels, 368);
        assert!(
            r.covers
                .iter()
                .all(|&n| p.frame().instances[n].params[0] != Kind::Backdrop as u32 as f32)
        );
        assert!(!inside(
            Rect::new(24., 34., 110., 96.),
            [21.25, 30.8, 290., 200.],
            [22.; 4]
        ));
        assert!(!inside(
            Rect::new(25., 40., 110., 96.),
            [0., 0., 290., 200.],
            [f32::NAN; 4]
        ));
        let mut cache = crate::shell::wallpaper::PreviewCache::default();
        p.begin_frame(368, 240, 1., Color::BLACK);
        p.wallpaper_preview(
            Rect::new(10., 10., 185., 100.),
            0.,
            Color::WHITE,
            crate::shell::Wallpaper::Alpine,
            &mut cache,
        );
        p.end_frame();
        r.render(p.frame(), &p.fonts.atlas, &mut pixels, 368);
        assert!(!p.frame().previews.is_empty());
        assert!(r.covers.is_empty());
        assert_eq!(r.background_key(), 0);
        assert!(r.blur.is_empty());
        for color in [Color::WHITE, Color::BLACK] {
            p.begin_frame(368, 240, 1., color);
            p.end_frame();
            assert_eq!(
                r.render(p.frame(), &p.fonts.atlas, &mut pixels, 368),
                [p.screen]
            );
            assert!(pixels.iter().all(|&c| c == color.to_bgra_u32()));
        }
        assert!(!worth_saving(Rect::new(0., 0., 20., 20.), 1920, 1080));
        assert!(!worth_saving(Rect::new(0., 0., 1024., 1080.), 1920, 1080));
        assert!(!worth_saving(Rect::new(0., 0., 1400., 80.), 1920, 100));
    }
}
