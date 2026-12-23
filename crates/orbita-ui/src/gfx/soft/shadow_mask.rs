//! Retain the shape of the active window's shadow, never its background.
//! Coordinates are relative to an integral pixel origin, with a ring of
//! rows for vertical motion. The blur may extend beyond a pixel boundary.

use super::{Instance, Px, Rect, Vec, pack, unpack};

#[derive(Clone, Copy, Default, PartialEq)]
struct Row {
    local: i32,
    spans: [(usize, usize); 2],
}

#[derive(Default)]
pub(super) struct Cache {
    key: Option<Instance>,
    origin: (usize, i32),
    rows: Vec<Option<Row>>,
    pixels: Vec<f32>,
    width: usize,
    #[cfg(test)]
    pub(super) hits: usize,
}

impl Cache {
    pub(super) fn begin(&mut self, inst: &Instance, area: Rect) -> bool {
        let width = area.w as usize;
        let height = area.h as usize;
        // Bound the extra storage of a worker, including untrusted shapes.
        // At 1080p a 4-vCPU worker owns only 180 rows of this mask.
        if width < 64
            || height < 16
            || width.saturating_mul(height) > 524_288
            || !inst.rect.iter().all(|&v| v.abs() <= 65_536.)
            || !inst
                .uv
                .iter()
                .chain(&inst.grad0)
                .all(|&v| v.abs() <= 65_536. && v == super::math::floor(v))
        {
            return false;
        }
        // At 150% scale the standard shadow expands each integral shape
        // by 157.5 pixels. Only the quad used for culling has this fraction.
        // Both sampled shapes (uv and grad0) still require exact integer
        // translation. Keep the cache key and row origin in device pixels.
        let x = super::math::floor(inst.rect[0]);
        let y = super::math::floor(inst.rect[1]);
        let mut key = *inst;
        key.rect[0] = area.x - x;
        key.rect[1] = 0.;
        key.uv[0] -= x;
        key.uv[1] -= y;
        key.grad0[0] -= x;
        key.grad0[1] -= y;
        key.clip = [0.; 4]; // Caller already proved a full rectangular clip.
        if self.key != Some(key) || self.width != width || self.rows.len() < height {
            let len = width * height;
            if self
                .pixels
                .try_reserve_exact(len.saturating_sub(self.pixels.len()))
                .is_err()
                || self
                    .rows
                    .try_reserve_exact(height.saturating_sub(self.rows.len()))
                    .is_err()
            {
                return false;
            }
            self.rows.clear();
            self.rows.resize(height, None);
            self.pixels.resize(len, 0.);
            self.key = Some(key);
            self.width = width;
        }
        self.origin = (area.x as usize, y as i32);
        true
    }

    /// Return the density slice for a source row. The window's rounded
    /// exclusion can change the spans at a band boundary or clipped edge.
    pub(super) fn row(&mut self, y: usize, spans: [(usize, usize); 2]) -> (&mut [f32], bool) {
        let (left, top) = self.origin;
        let key = Row {
            local: y as i32 - top,
            spans: spans.map(|(a, b)| (a - left, b - left)),
        };
        let slot = key.local as usize % self.rows.len();
        let hit = self.rows[slot].replace(key) == Some(key);
        let base = slot * self.width;
        let row = &mut self.pixels[base..base + self.width];
        if !hit {
            // Some scalar edge samples have zero mask coverage and are
            // skipped altogether. Never inherit density from a recycled row.
            row.fill(0.);
        }
        #[cfg(test)]
        {
            self.hits += usize::from(hit);
        }
        (row, hit)
    }
}

pub(super) fn blend(color: Px, weights: &[f32], pixels: &mut [u32]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    let (weights, pixels) = {
        let end = weights.len() & !3;
        super::shadow_sse::blend(color, &weights[..end], &mut pixels[..end]);
        (&weights[end..], &mut pixels[end..])
    };
    for (&density, dst) in weights.iter().zip(pixels) {
        let src = color.scale(density);
        if src.a > 0.0005 {
            *dst = pack(src.over(unpack(*dst)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{draw_shadow_rows, draw_window_shadow, inst_bounds, snap_out},
        *,
    };
    use crate::{gfx::Painter, tokens::ThemeMode};

    #[test]
    fn half_pixel_blur_padding_preserves_mask_on_integer_device_motion() {
        let mut p = Painter::new();
        let mut cache = Cache::default();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let (stride, rows) = (1461, 92);
        for (i, (x, y)) in [(100., 68.), (102., 68.), (140., 72.), (138.5, 72.)]
            .into_iter().enumerate()
        {
            p.begin_frame(1440, 900, 1.5, crate::Color::BLACK);
            p.shadow(Rect::new(x, y, 360., 420.), 18., crate::shell::window_shadow(ThemeMode::Dark, 1.));
            p.end_frame();
            let inst = &p.frame().instances[0];
            let area = snap_out(inst_bounds(inst)).intersect(&Rect::new(0., 0., 1440., rows as f32));
            let mut actual = alloc::vec![0xff23a957 + i as u32; stride * rows];
            let mut expected = actual.clone();
            let hits = cache.hits;
            draw_window_shadow(inst, area, &mut actual, stride.into(), &mut a, Some(&mut cache));
            draw_shadow_rows(inst, area, &mut expected, stride.into(), &mut b);
            assert_eq!(actual.iter().zip(&expected).position(|(a, b)| a != b), None);
            assert_eq!(cache.hits > hits, i == 1 || i == 2, "translation {i}");
        }
    }

    #[test]
    fn translated_masks_follow_vertical_rows_clipping_and_changing_backgrounds() {
        let (width, height, stride) = (835, 491, 842);
        let mut p = Painter::new();
        let mut cache = Cache::default();
        let mut a = Vec::new();
        let mut b = Vec::new();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let previous = cache.hits;
            for (i, (x, y)) in [
                (100., 87.),
                (121., 87.),
                (173., 93.),
                (200., 78.),
                (106., 82.),
                (3., 54.),
                (3., 62.),
                (3.5, 62.),
                (140., 46.),
            ]
            .into_iter()
            .enumerate()
            {
                p.begin_frame(width, height, 1., crate::Color::BLACK);
                p.shadow(
                    Rect::new(x, y, 401., 247.),
                    18.,
                    crate::shell::window_shadow(mode, 1.),
                );
                p.end_frame();
                let inst = &p.frame().instances[0];
                let area =
                    snap_out(inst_bounds(inst)).intersect(&Rect::new(0., 27., width as f32, 328.));
                let mut actual: Vec<_> = (0..stride * height as usize)
                    .map(|n| 0xff00_0000 | ((n + 1721 * i) as u32).wrapping_mul(0x73fb71))
                    .collect();
                let mut expected = actual.clone();
                let hits = cache.hits;
                draw_window_shadow(
                    inst,
                    area,
                    &mut actual,
                    stride.into(),
                    &mut a,
                    Some(&mut cache),
                );
                draw_shadow_rows(inst, area, &mut expected, stride.into(), &mut b);
                let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
                assert!(mismatch.is_none(), "frame {i} {mode:?}, pixel {mismatch:?}");
                if i == 7 {
                    assert_eq!(hits, cache.hits, "fractional motion cannot reuse a mask");
                }
            }
            assert!(cache.hits > previous + 600, "no vertical reuse in {mode:?}");
        }
        assert!(!cache.begin(&Instance::default(), Rect::new(0., 0., 2048., 1080.)));
    }
}
