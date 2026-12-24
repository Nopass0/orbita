//! Row cache for fully covered opaque image bands. The cache is private to
//! one draw, so independent compositor workers never contend for a row.
use super::{BitmapWallpaper, interpolate, sample_axis};
use core::ops::Range;

const COLUMNS: usize = 384;

impl BitmapWallpaper {
    /// All coordinate and buffer checks happen in blit_faded_preview.
    pub(super) fn opaque_rows(
        &self,
        target: &mut [u32],
        stride: usize,
        card: [i32; 4],
        x: Range<i32>,
        y: Range<i32>,
        scale: f32,
    ) {
        let [left, top, width, height] = card;
        let (w, h) = (width as usize, height as usize);
        let count = (x.end - x.start) as usize;
        if w == self.width && h == self.height {
            let src = (x.start - left) as usize;
            let dst = x.start as usize;
            for py in y {
                let from = (py - top) as usize * w + src;
                let to = py as usize * stride + dst;
                target[to..to + count].copy_from_slice(&self.pixels[from..from + count]);
            }
            return;
        }
        // Each segment uses at most 5.25 KiB of stack, even for 8K-wide
        // output. Reuse the lower sampled row when scaling up. Preserve
        // horizontal-then-vertical fixed-point rounding at every pixel.
        let mut offsets = [(0u16, 0u16, 0u16); COLUMNS];
        let mut lines = [[0u32; COLUMNS]; 2];
        for chunk in (0..count).step_by(COLUMNS) {
            let n = (count - chunk).min(COLUMNS);
            let columns = &mut offsets[..n];
            let x_origin = (x.start - left) as usize + chunk;
            for (i, column) in columns.iter_mut().enumerate() {
                let (a, b, f) = sample_axis(x_origin + i, w, self.width, scale);
                *column = (a as u16, b as u16, f as u16);
            }
            let mut row_ids = [usize::MAX; 2];
            let mut upper = 0;
            for py in y.clone() {
                let (a, b, f) = sample_axis((py - top) as usize, h, self.height, scale);
                if row_ids[upper ^ 1] == a {
                    upper ^= 1;
                }
                for (index, row) in [(upper, a), (upper ^ 1, b)] {
                    if row_ids[index] == row || (index != upper && f == 0) {
                        continue;
                    }
                    let source = &self.pixels[row * self.width..][..self.width];
                    for (out, &(l, r, t)) in lines[index][..n].iter_mut().zip(&*columns) {
                        *out = interpolate(source[l as usize], source[r as usize], t as u32);
                    }
                    row_ids[index] = row;
                }
                let dst = py as usize * stride + x.start as usize + chunk;
                let out = &mut target[dst..dst + n];
                let aa = &lines[upper][..n];
                let bb = &lines[upper ^ 1][..n];
                if f == 0 {
                    out.copy_from_slice(aa);
                } else {
                    for ((pixel, &lo), &hi) in out.iter_mut().zip(aa).zip(bb) {
                        *pixel = interpolate(lo, hi, f);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Instance;
    use alloc::vec;

    fn scene(w: usize, h: usize) -> BitmapWallpaper {
        BitmapWallpaper {
            width: w,
            height: h,
            opaque: true,
            pixels: (0..w * h)
                .map(|i| 0xff000000 | (i as u32).wrapping_mul(173239) & 0x00ffffff)
                .collect::<alloc::vec::Vec<_>>().into(),
        }
    }

    #[test]
    fn clipped_bands_match_general_sampler_with_subpixel_corners_and_stride() {
        for ((iw, ih), w, h, left, top, round) in [
            ((13, 17), 801, 73, -17, -14, 0),
            ((31, 18), 1905, 109, -428, -13, 7),
            ((799, 23), 799, 23, -18, 3, 0),
            ((127, 66), 108, 70, 18, 4, 4),
            ((1024, 720), 637, 416, -7, -21, 19),
            ((94, 55), 8192, 4612, -2112, -405, 0),
            ((32, 12), 768, 160, -12, -12, 0),
        ] {
            let mut image = scene(iw, ih);
            let width = 811;
            let height = 123;
            let stride = width + 3;
            let input = [left, top, w, h];
            let mut optimized = vec![0xff71a3bc; stride * height];
            let mut reference = optimized.clone();
            let mut inst = Instance::default();
            inst.clip = [0.4, 0.31, width as f32 - 0.5, height as f32 + 2.7];
            inst.extra[0] = 16.;
            let run = |image: &BitmapWallpaper, target: &mut [u32], split| {
                for (y0, y1) in [(0, 4), (4, 93), (93, 123)] {
                    for (x0, x1) in [(2, split), (split, 788), (788, width as i32)] {
                        image.blit_faded_preview(
                            target,
                            (width, height, stride),
                            input,
                            [x0, y0, x1, y1],
                            round,
                            1.,
                            Some((&inst, 3)),
                            [0.; 2],
                        );
                    }
                }
            };
            for split in [2, 27] {
                optimized.fill(0xff71a3bc);
                reference.fill(0xff71a3bc);
                image.opaque = true;
                run(&image, &mut optimized, split);
                image.opaque = false;
                run(&image, &mut reference, split);
                assert!(
                    optimized.iter().zip(&reference).all(|(a, b)| a == b),
                    "source {iw}x{ih} destination {w}x{h} split {split}"
                );
            }
        }
    }

    #[test]
    fn media_size_limits_do_not_change_public_thumbnail_contract() {
        let image = scene(1, 1);
        let mut pixels = [0x1234; 16];
        let clip = [0, 0, 4, 4];
        let viewport = (4, 4, 4);
        assert!(!image.blit_preview(&mut pixels, viewport, [0, 0, 385, 200], clip));
        assert!(!image.blit_sprite(&mut pixels, viewport, [0, 0, 8193, 2160], clip, 0));
        assert!(!image.blit_sprite(&mut pixels, viewport, [0, 0, 2048, 8193], clip, 0));
        assert_eq!(pixels, [0x1234; 16]);
        assert!(image.blit_sprite(&mut pixels, viewport, [0, 0, 3840, 2160], clip, 0));
        assert_eq!(pixels, [0xff000000; 16]);
    }

    #[test]
    #[ignore = "release media sampling benchmark"]
    fn media_sampling_timing() {
        extern crate std;
        for (iw, ih, w, h) in [
            (320, 180, 1280, 720),
            (1280, 720, 1280, 720),
            (1280, 720, 1920, 1080),
        ] {
            let mut image = scene(iw, ih);
            let mut target = vec![0u32; w * h];
            let mut times = [[0u128; 21]; 2];
            let mut reference = alloc::vec::Vec::new();
            for i in 0..21 {
                for flag in [i % 2, 1 - i % 2] {
                    image.opaque = flag == 1;
                    let start = std::time::Instant::now();
                    image.blit_sprite(
                        core::hint::black_box(&mut target),
                        (w, h, w),
                        [0, 0, w as i32, h as i32],
                        [0, 0, w as i32, h as i32],
                        0,
                    );
                    let elapsed = start.elapsed().as_nanos();
                    if reference.is_empty() {
                        reference = target.clone();
                    }
                    assert_eq!(reference, target);
                    times[flag][i] = elapsed;
                }
            }
            for (mode, samples) in times.iter_mut().enumerate() {
                samples.sort_unstable();
                std::println!(
                    "media {iw}x{ih} to {w}x{h} cached={mode} p50={} p95={} ns",
                    samples[10],
                    samples[19]
                );
            }
        }
    }
}
