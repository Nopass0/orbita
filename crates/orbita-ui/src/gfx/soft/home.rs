//! A phone pull-down refracts the launcher's own pixels. No previous
//! framebuffer or application surface is sampled. Build a prefix once,
//! before the parallel strips, then share its immutable reduced backdrop.
use super::{Atlas, BLUR_DOWN, Frame, Px, Rect, SoftRenderer, Vec, box_blur, layers, pack};

// At most 2 MiB for a 480x1040 launch surface, plus its 1/16-size blur.
// Larger displays and unusual display lists keep the wallpaper path.
const LIMIT: usize = 512 * 1024;
const LIST_LIMIT: usize = 2048;

#[derive(Default)]
pub(super) struct Surface {
    pub end: usize,
    pub generation: usize,
    pub pixels: Vec<u32>,
    pub blur: Vec<u32>,
    order: Vec<u64>,
    atlas: u32,
    wallpaper: usize,
}

fn resize<T: Copy + Default>(v: &mut Vec<T>, n: usize) -> Option<()> {
    v.try_reserve_exact(n.saturating_sub(v.len())).ok()?;
    v.resize(n, T::default());
    Some(())
}

impl Surface {
    fn filter(&mut self, stride: usize, w: usize, h: usize) -> Option<()> {
        let mut reduced = Vec::<[f32; 3]>::new();
        let mut horizontal = Vec::new();
        let mut columns = Vec::new();
        resize(&mut reduced, w * h)?;
        resize(&mut horizontal, w * h)?;
        resize(&mut columns, w)?;
        resize(&mut self.blur, w * h)?;
        const SCALE: usize = BLUR_DOWN as usize;
        const FACTOR: f32 = 1.0 / (255 * SCALE * SCALE) as f32;
        // Add the separated R/B lanes together while the taps are integral.
        // The maximum total per lane for 4x4 is only 4080.
        for (y, row) in reduced.chunks_exact_mut(w).enumerate() {
            for (x, c) in row.iter_mut().enumerate() {
                let mut rb = 0;
                let mut g = 0;
                for t in 0..SCALE {
                    let offset = (y * SCALE + t) * stride + x * SCALE;
                    for &pixel in &self.pixels[offset..offset + SCALE] {
                        rb += pixel & 0x00ff_00ff;
                        g += (pixel >> 8) & 255;
                    }
                }
                *c = [
                    (rb >> 16) as f32 * FACTOR,
                    g as f32 * FACTOR,
                    (rb & 65535) as f32 * FACTOR,
                ];
            }
        }
        // Three radius-3 passes at quarter resolution give sigma ≈ 14
        // physical pixels. Labels disappear but colour stays inside the
        // footprint of an icon rather than bleeding across two columns.
        for _ in 0..3 {
            box_blur(&mut reduced, &mut horizontal, &mut columns, w, h, 3);
        }
        for (dst, [r, g, b]) in self.blur.iter_mut().zip(reduced) {
            *dst = pack(Px { r, g, b, a: 1. });
        }
        Some(())
    }
}

impl SoftRenderer {
    pub(super) fn prepare_home(
        &mut self,
        frame: &Frame,
        atlas: &Atlas,
        cached: Option<(usize, usize)>,
        order: &[u64],
    ) {
        if !self.capture_home(frame, atlas, cached, order) && self.home.take().is_some() {
            self.force_full = true;
        }
    }

    fn capture_home(
        &mut self,
        frame: &Frame,
        atlas: &Atlas,
        cached: Option<(usize, usize)>,
        order: &[u64],
    ) -> bool {
        let (Some(end), Some((0, begin))) = (frame.home_end, cached) else {
            return false;
        };
        let n = (self.width as usize).saturating_mul(self.height as usize);
        if self.background_generation == 0
            || frame.fresh_background
            || self.width.min(self.height) < 128
            || n > LIMIT
            || self.cache.len() != n
            || self.blur.is_empty()
            || begin >= end
            || end > LIST_LIMIT
            || end >= frame.instances.len()
            || frame.previews.iter().any(|p| p.stream.is_some())
            || frame.background_fraction.is_some_and(|k| k < 256)
        {
            return false;
        }
        let Some(order) = order.get(..end - begin) else {
            return false;
        };
        if let Some(s) = &self.home
            && s.wallpaper == self.background_generation
            && s.end == end
            && s.atlas == atlas.generation
            && s.order == order
        {
            return true;
        }
        self.force_full = true;
        let mut scene = self.home.take().unwrap_or_default();
        if resize(&mut scene.pixels, n).is_none() || resize(&mut scene.order, order.len()).is_none()
        {
            return false;
        }
        let mut scratch = core::mem::take(&mut self.raster);
        self.compose_prefix(
            frame,
            atlas,
            &[Rect::new(0., 0., self.width as f32, self.height as f32)],
            0,
            &mut scene.pixels,
            self.width as usize,
            &mut scratch,
            end,
        );
        self.raster = scratch;
        if scene
            .filter(
                self.width as usize,
                self.blur_w as usize,
                self.blur_h as usize,
            )
            .is_none()
        {
            return false;
        }
        scene.wallpaper = self.background_generation;
        scene.generation = layers::next_generation();
        scene.atlas = atlas.generation;
        scene.end = end;
        scene.order.copy_from_slice(order);
        self.home = Some(scene);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Color;
    use crate::gfx::{Paint, Painter, soft::RasterScratch};

    fn paint(p: &mut Painter, key: u32, tile: Color, pull: f32, capture: bool) {
        p.begin_frame(256, 360, 1., Color::BLACK);
        p.begin_cached(key);
        p.rect(p.screen, 0., Paint::Solid(Color::rgb_hex(0x154270)));
        p.end_cached();
        p.rect(Rect::new(10., 12., 220., 193.), 17., Paint::Solid(tile));
        if capture {
            p.mark_home();
        }
        p.rect(p.screen, 0., Paint::Solid(Color::BLACK.fade(0.28 * pull)));
        p.backdrop(Rect::new(0., 0., 256., pull * 360.), 0., 12., 1.);
        p.lens(
            Rect::new(32., 36., 140., 130.),
            21.,
            [Color::WHITE.fade(0.21); 2],
            0.9,
        );
        p.end_frame();
    }

    #[test]
    fn pull_down_sees_widgets_but_never_flattens_a_foreground_into_the_next_session() {
        let mut p = Painter::new();
        let mut sr = SoftRenderer::new(256, 360);
        let mut pixels = alloc::vec![0x6e6e6e; 264 * 360];
        let mut generation = 0;
        let a = Color::rgb_hex(0xf42310);
        let b = Color::rgb_hex(0x13ef18);
        for (pass, (key, c, pull, capture)) in [
            (3, a, 0.25, true),
            (3, a, 0.68, true),
            (3, b, 1., true),
            (4, b, 0.81, true),
            (4, a, 0.77, false),
            (4, a, 0.93, true),
        ]
        .into_iter()
        .enumerate()
        {
            paint(&mut p, key, c, pull, capture);
            let frame = p.frame();
            let atlas = &p.fonts.atlas;
            let damage = sr.plan(frame, atlas, |_| {});
            assert_eq!(sr.home.is_some(), capture);
            if let Some(root) = &sr.home {
                assert_eq!(root.generation == generation, pass == 1);
                generation = root.generation;
            }
            for (idx, rows) in pixels.chunks_mut(264 * 49).enumerate() {
                sr.compose_rows(
                    frame,
                    atlas,
                    &damage,
                    idx * 49,
                    rows,
                    264,
                    &mut RasterScratch::default(),
                );
            }
            let mut expected = alloc::vec![0x6e6e6e; 264 * 360];
            let mut plain = SoftRenderer::new(256, 360);
            plain.render(frame, atlas, &mut expected, 264);
            assert!(pixels == expected, "home band mismatch in pass {pass}");
            let px = pixels[65 * 264 + 90];
            let [blue, green, red, _] = px.to_le_bytes();
            assert!(
                if !capture {
                    blue > red
                } else if c == a {
                    red > green
                } else {
                    green > red
                },
                "glass in pass {pass} sampled {px:08x}"
            );
        }
    }

    #[test]
    fn identity_change_never_uses_old_home_pixels_and_memory_is_bounded() {
        let mut p = Painter::new();
        let mut sr = SoftRenderer::new(256, 360);
        paint(&mut p, 10, Color::WHITE, 0.65, true);
        let mut f = p.frame().clone();
        let atlas = &p.fonts.atlas;
        sr.plan(&f, atlas, |_| {});
        assert!(sr.home.is_some());
        f.fresh_background = true;
        assert!(!sr.plan(&f, atlas, |_| {}).is_empty());
        assert!(sr.home.is_none());
        f.fresh_background = false;
        f.home_end = Some(usize::MAX);
        sr.plan(&f, atlas, |_| {});
        assert!(sr.home.is_none());
        f.home_end = Some(2);
        f.width = 1097;
        f.height = 600;
        sr.plan(&f, atlas, |_| {});
        assert!(sr.home.is_none());
    }
}
