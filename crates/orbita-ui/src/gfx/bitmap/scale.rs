//! Band-independent cover sampling for media, thumbnails and wallpapers.
//! A tile holds 3.5 KiB regardless of the display or source resolution.

use super::{BitmapWallpaper, corner_weight, interpolate, sample_axis};
use super::super::{Instance, soft::clip_coverage};
use core::ops::Range;

const TILE: usize = 256;

// All constructors bound source axes to 8192 pixels or fewer.
type Tap = (u16, u16, u16);

/// Whole rows of one damage band, in worker-local coordinates. A margin
/// beyond the corner boxes puts every centre along a straight clip edge:
/// the rounded-rectangle distance is then the larger of two axis distances.
/// Each is maximal at an endpoint. Use the scalar coverage function there
/// as well, since a fractional horizontal clip can expose a partial pixel.
pub(super) fn window_rows(
    inst: &Instance, first: usize, x: Range<i32>, y: Range<i32>,
) -> Option<Range<i32>> {
    let [l, t, r, b] = inst.clip;
    let radius = inst.extra[0];
    if first > 65_536 || x.start < 0 || y.start < 0 || x.is_empty() || y.is_empty()
        || x.end > 65_536 || y.end > 65_536
        || x.end - x.start < 96 || !(l < r && t < b && radius > 0.)
        || ![l, t, r, b, radius].into_iter().all(|v| v.abs() <= 65_536.)
    {
        return None;
    }
    let lo = y.start.max(libm::ceilf(t + radius + 1.) as i32 - first as i32);
    let hi = y.end.min(libm::floorf(b - radius - 1.) as i32 - first as i32);
    if hi - lo < 4 { return None; }
    for py in [lo, hi - 1] {
        for px in [x.start, x.end - 1] {
            if clip_coverage(inst, px as f32 + 0.5, (py as usize + first) as f32 + 0.5) != 1. {
                return None;
            }
        }
    }
    Some(lo..hi)
}

impl BitmapWallpaper {
    /// The first target pixel is already clipped to the visible region.
    /// Source positions remain relative to the *entire* destination card,
    /// including clipped areas and all other workers' bands.
    pub(super) fn paint_cover(
        &self,
        target: &mut [u32],
        stride: usize,
        size: (usize, usize),
        region: [usize; 4],
        coverage: (usize, u32),
    ) -> bool {
        let (w, h) = size;
        let [x, y, width, height] = region;
        // An even unit-scale crop lands exactly on texels. This also
        // handles rounded video and photo windows at native resolution.
        if w <= self.width
            && h <= self.height
            && (w == self.width || h == self.height)
            && (self.width - w) % 2 == 0
            && (self.height - h) % 2 == 0
        {
            let left = (self.width - w) / 2 + x;
            let top = (self.height - h) / 2 + y;
            let mut written = false;
            for (i, row) in target.chunks_mut(stride).take(height).enumerate() {
                let start = (top + i) * self.width + left;
                let source = &self.pixels[start..start + width];
                written |= paint_row(
                    &mut row[..width],
                    source,
                    source,
                    0,
                    size,
                    (x, y + i),
                    coverage,
                );
            }
            return written;
        }
        self.scale_tiles(target, stride, size, region, coverage)
    }

    #[inline(never)]
    fn scale_tiles(
        &self,
        target: &mut [u32],
        stride: usize,
        size: (usize, usize),
        region: [usize; 4],
        coverage: (usize, u32),
    ) -> bool {
        let (w, h) = size;
        let [x, y, width, height] = region;
        let scale = (w as f32 / self.width as f32).max(h as f32 / self.height as f32);
        let mut written = false;
        let mut taps = [(0, 0, 0); TILE];
        let mut first = [0; TILE];
        let mut second = [0; TILE];
        for offset in (0..width).step_by(TILE) {
            let len = (width - offset).min(TILE);
            let taps = &mut taps[..len];
            for (i, tap) in taps.iter_mut().enumerate() {
                let (l, r, wx) = sample_axis(x + offset + i, w, self.width, scale);
                *tap = (l as u16, r as u16, wx as u16);
            }
            let (mut a, mut b) = (&mut first[..len], &mut second[..len]);
            let (mut last_a, mut last_b) = (usize::MAX, usize::MAX);
            for (i, row) in target.chunks_mut(stride).take(height).enumerate() {
                let (top, bottom, wy) = sample_axis(y + i, h, self.height, scale);
                // Consecutive rows reuse one or both horizontal filters on
                // enlargement. Swap two references instead of copying pixels.
                if top == last_b {
                    core::mem::swap(&mut a, &mut b);
                    core::mem::swap(&mut last_a, &mut last_b);
                }
                if top != last_a {
                    self.horizontal(top, taps, a);
                    last_a = top;
                }
                if wy != 0 && bottom != last_b {
                    self.horizontal(bottom, taps, b);
                    last_b = bottom;
                }
                written |= paint_row(
                    &mut row[offset..offset + len],
                    a,
                    b,
                    wy,
                    size,
                    (x + offset, y + i),
                    coverage,
                );
            }
        }
        written
    }

    fn horizontal(&self, y: usize, taps: &[Tap], dest: &mut [u32]) {
        let row = &self.pixels[y * self.width..][..self.width];
        for (out, &(l, r, weight)) in dest.iter_mut().zip(taps) {
            *out = interpolate(row[l as usize], row[r as usize], u32::from(weight));
        }
    }
}

fn paint_row(
    out: &mut [u32],
    a: &[u32],
    b: &[u32],
    wy: u32,
    (w, h): (usize, usize),
    (x, y): (usize, usize),
    (radius, opacity): (usize, u32),
) -> bool {
    let inset = if y < radius || h - y <= radius {
        radius
    } else {
        0
    };
    let start = inset.saturating_sub(x).min(out.len());
    let end = (w - inset).saturating_sub(x).min(out.len());
    if opacity != 256 {
        for i in start..end {
            let sample = if wy == 0 {
                a[i]
            } else {
                interpolate(a[i], b[i], wy)
            };
            out[i] = interpolate(out[i], sample, opacity);
        }
    } else if wy == 0 {
        out[start..end].copy_from_slice(&a[start..end]);
    } else {
        for ((d, &top), &bottom) in out[start..end]
            .iter_mut()
            .zip(&a[start..end])
            .zip(&b[start..end])
        {
            *d = interpolate(top, bottom, wy);
        }
    }
    let mut written = start < end;
    for i in (0..start).chain(end..out.len()) {
        let weight = (corner_weight(x + i, y, w, h, radius) * opacity + 128) >> 8;
        if weight != 0 {
            let color = if wy == 0 {
                a[i]
            } else {
                interpolate(a[i], b[i], wy)
            };
            out[i] = if weight == 256 {
                color
            } else {
                interpolate(out[i], color, weight)
            };
            written = true;
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn full_cover_requires_both_edges_in_the_same_clip_and_band() {
        let mut inst = Instance { clip: [0., 20., 249., 269.], ..Instance::default() };
        inst.extra[0] = 20.;
        assert_eq!(window_rows(&inst, 10, 0..249, 0..300), Some(31..238));
        assert_eq!(window_rows(&inst, 111, 0..249, 0..16), Some(0..16));
        assert_eq!(window_rows(&inst, 20, 20..210, 0..19), None);
        assert_eq!(window_rows(&inst, 0, 12..62, 40..240), None);
        assert_eq!(window_rows(&inst, usize::MAX, 0..220, 0..64), None);
        inst.clip[0] = 0.125;
        assert_eq!(window_rows(&inst, 111, 0..200, 0..16), None);
        inst.clip[2] = 248.875;
        assert_eq!(window_rows(&inst, 111, 1..249, 0..16), None);
        assert_eq!(window_rows(&inst, 111, 1..248, 0..16), Some(0..16));
        inst.clip[1] = f32::NAN;
        assert_eq!(window_rows(&inst, 111, 1..248, 0..16), None);
    }

    #[test]
    fn fading_window_matches_scalar_under_rounded_damage_and_band_clips() {
        let (width, height, stride) = (732, 389, 737);
        // The first two cards use the shell's initial scale and opacity.
        for ((sw, sh), card, bounds, radius) in [
            ((720, 600), [8, -216, 716, 597], [8.016, -261.9512, 723.984, 380.4312], 19.888),
            ((250, 250), [23, 33, 249, 249], [23.1, -13.7, 271.79, 281.2], 19.888),
            ((512, 245), [100, 9, 512, 245], [100., 9., 612., 254.], 24.),
            ((331, 210), [-12, 83, 694, 374], [-12., 83., 682., 456.8], 28.5),
        ] {
            let mut surface = BitmapWallpaper {
                width: sw, height: sh, opaque: true,
                pixels: (0..sw * sh).map(|i| 0xff00_0000 | (i as u32).wrapping_mul(172391))
                    .collect::<alloc::vec::Vec<_>>().into(),
            };
            let mut inst = Instance { clip: bounds, ..Instance::default() };
            inst.extra[0] = radius;
            for alpha in [1. / 256., 0.84, 0.991, 1.] {
                let mut fast = vec![0xff31_7a90; stride * height];
                let mut scalar = fast.clone();
                let left = libm::ceilf(bounds[0]) as i32;
                let right = libm::floorf(bounds[2]) as i32;
                for (first, last) in [(0, 24), (24, 161), (161, height)] {
                    let h = last - first;
                    let card = [card[0], card[1] - first as i32, card[2], card[3]];
                    for (x0, x1) in [(left, 123), (123, right)] {
                        let mut draw = |out: &mut [u32], opaque| {
                            // Suppress the optimization without changing a single texel.
                            surface.opaque = opaque;
                            surface.blit_faded_preview(
                                &mut out[first * stride..last * stride], (width, h, stride), card,
                                [x0, 0, x1, h as i32], 0, alpha, Some((&inst, first)), [0.; 2],
                            )
                        };
                        assert_eq!(draw(&mut fast, true), draw(&mut scalar, false));
                    }
                }
                let difference = fast.iter().zip(&scalar).position(|(a, b)| a != b);
                assert!(difference.is_none(), "{sw}x{sh} alpha {alpha} at {difference:?}");
            }
        }
    }

    #[test]
    fn tiled_sampling_matches_scalar_cover_and_clipping() {
        let (width, height, stride) = (592, 107, 603);
        for ((sw, sh), (w, h), radius) in [
            ((578, 100), (578, 100), 16),
            ((584, 100), (578, 100), 38),
            ((585, 100), (578, 100), 7),
            ((578, 100), (578, 63), 26),
            ((578, 100), (578, 64), 0),
            ((621, 111), (513, 88), 16),
            ((128, 38), (523, 103), 21),
            ((1, 1), (527, 66), 500),
            ((2, 5), (24, 99), 12),
        ] {
            let bitmap = BitmapWallpaper {
                opaque: true,
                width: sw,
                height: sh,
                pixels: (0..sw * sh)
                    .map(|i| 0xff00_0000 | (i as u32).wrapping_mul(172391))
                    .collect::<alloc::vec::Vec<_>>()
                    .into(),
            };
            let mut actual = vec![0x916b_5974; stride * height];
            let mut expected = actual.clone();
            let scale = (w as f32 / sw as f32).max(h as f32 / sh as f32);
            let r = (radius as usize).min(w / 2).min(h / 2);
            for clip in [
                [0, 0, 600, 13],
                [0, 13, 51, 80],
                [51, 13, 593, 80],
                [0, 80, 580, 108],
            ] {
                let mut written = false;
                for py in clip[1] as usize..height.min(clip[3] as usize) {
                    for px in clip[0] as usize..width.min(clip[2] as usize) {
                        if py < 4 || py >= h + 4 || px + 5 >= w {
                            continue;
                        }
                        let (x, y) = (px + 5, py - 4);
                        let coverage = corner_weight(x, y, w, h, r);
                        if coverage == 0 {
                            continue;
                        }
                        let (l, right, wx) = sample_axis(x, w, sw, scale);
                        let (t, b, wy) = sample_axis(y, h, sh, scale);
                        let source = |row: usize| {
                            interpolate(
                                bitmap.pixels[row * sw + l],
                                bitmap.pixels[row * sw + right],
                                wx,
                            )
                        };
                        let dest = &mut expected[py * stride + px];
                        *dest = interpolate(*dest, interpolate(source(t), source(b), wy), coverage);
                        written = true;
                    }
                }
                assert_eq!(
                    bitmap.blit_rounded_preview(
                        &mut actual,
                        (width, height, stride),
                        [-5, 4, w as i32, h as i32],
                        clip,
                        radius,
                    ),
                    written
                );
            }
            let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
            assert!(mismatch.is_none(), "{sw}x{sh} to {w}x{h} at {mismatch:?}");
        }
    }
}
