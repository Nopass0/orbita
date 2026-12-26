//! A compute-only guest has no VirGL context. Keep the same ordered batches,
//! cached wallpaper, glyphs and paths as the Venus and GL renderers.
use super::super::{Atlas, Frame, GpuRenderer, Sprites, Vec, checked_pixels};
use super::{Images, MAX_INSTANCES, Outcome, SIZES, SPRITE_ATLAS, TILE, Tiles};

/// Persistent guest resources for a host that consumes compute display lists.
pub struct Canvas {
    cache: GpuRenderer,
    tiles: Tiles,
}

fn surface(w: u32, h: u32) -> Option<usize> {
    let pixels = checked_pixels(w, h).ok()?;
    let backdrop = w.div_ceil(TILE) * h.div_ceil(TILE);
    (pixels + backdrop as usize <= SIZES[2] as usize / 4).then_some(pixels)
}

fn cleared(len: usize) -> Option<Vec<u32>> {
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0);
    Some(data)
}

impl Canvas {
    /// Avoid allocating vertex buffers or a second pyramid of render targets.
    pub fn new(w: u32, h: u32) -> Option<Self> {
        let wall = cleared(surface(w, h)?)?;
        let sprites = Sprites::with_pixels(cleared((SPRITE_ATLAS * SPRITE_ATLAS) as usize)?);
        Some(Self {
            cache: GpuRenderer::scene_cache(w, h, wall, sprites),
            tiles: Tiles::default(),
        })
    }

    /// Recreate only screen-sized data. The host keeps the atlas buffers
    /// resident when replacing its scanout texture.
    pub fn resize(&mut self, w: u32, h: u32) -> bool {
        let Some(n) = surface(w, h) else { return false };
        let cache = &mut self.cache;
        if (w, h) == (cache.w, cache.h) {
            return true;
        }
        if cache
            .wall
            .try_reserve_exact(n.saturating_sub(cache.wall.len()))
            .is_err()
        {
            return false;
        }
        cache.wall.resize(n, 0);
        cache.wall_key = 0;
        cache.wall_fade.discard();
        cache.w = w;
        cache.h = h;
        self.tiles.invalidate();
        true
    }

    /// The consumer copies only the supplied ranges, synchronously. Never
    /// reuse damage history after a failed submission or truncated scene.
    pub fn render(
        &mut self,
        frame: &Frame,
        atlas: &mut Atlas,
        send: impl FnOnce(&Tiles, &Images<'_>) -> bool,
    ) -> Outcome {
        let outcome = self.draw(frame, atlas, send);
        if outcome == Outcome::Fallback {
            self.tiles.invalidate();
            self.cache.invalidate_uploads();
        } else {
            self.cache.compute_last = true;
            self.cache.glyph_retry = false;
            self.cache.sprites.dirty = None;
        }
        outcome
    }

    fn draw(
        &mut self,
        frame: &Frame,
        atlas: &mut Atlas,
        send: impl FnOnce(&Tiles, &Images<'_>) -> bool,
    ) -> Outcome {
        let Ok(prepared) = self.cache.bake(None, frame, atlas, None, false) else {
            return Outcome::Fallback;
        };
        if self.cache.sprites.exhausted || self.cache.insts.len() >= MAX_INSTANCES {
            return Outcome::Fallback;
        }
        let scene = self
            .cache
            .scene(frame, atlas, prepared.wall_changed, prepared.glyph_dirty);
        if !self.tiles.prepare(&scene) {
            return Outcome::Fallback;
        }
        if self.tiles.update()[2] == 0 {
            Outcome::Unchanged
        } else if send(&self.tiles, &scene.images) {
            Outcome::Rendered
        } else {
            Outcome::Fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_ui::{
        Color,
        gfx::{Paint, Painter},
    };

    fn paint(p: &mut Painter, w: u32, h: u32, color: u32) {
        p.begin_frame(w, h, 1., Color::BLACK);
        p.begin_cached(1);
        p.rect(p.screen, 0., Paint::Solid(Color::BLACK));
        p.end_cached();
        p.rect(p.screen, 2., Paint::Solid(Color::rgb_hex(color)));
        p.end_frame();
    }

    #[test]
    fn rejects_overflow_and_recovers_after_failed_submit_without_stale_pixels() {
        assert!(Canvas::new(u32::MAX, 2).is_none());
        assert!(Canvas::new(2048, 2048).is_none());
        let mut p = Painter::new();
        let mut canvas = Canvas::new(33, 24).unwrap();
        paint(&mut p, 33, 24, 0x123456);
        let (frame, atlas) = p.frame_and_atlas();
        for accepted in [false, true] {
            let result = canvas.render(frame, atlas, |tiles, images| {
                assert_eq!(tiles.update(), [0, 0, 33, 24]);
                let mut count = 0;
                images.aligned_uploads(|_, _| count += 1);
                assert_eq!(count, 3);
                accepted
            });
            assert!(
                result
                    == if accepted {
                        Outcome::Rendered
                    } else {
                        Outcome::Fallback
                    }
            );
        }
        assert!(canvas.render(frame, atlas, |_, _| panic!("clean frame")) == Outcome::Unchanged);
        assert!(!canvas.resize(0, 0));
        assert!(canvas.resize(35, 25));
        paint(&mut p, 35, 25, 0x123456);
        let (frame, atlas) = p.frame_and_atlas();
        assert!(
            canvas.render(frame, atlas, |tiles, images| {
                assert_eq!(tiles.update(), [0, 0, 35, 25]);
                let mut size = 0;
                images.aligned_uploads(|offset, bytes| {
                    assert_eq!(offset, 0);
                    size += bytes.len();
                });
                assert_eq!(size, 35 * 25 * 4);
                true
            }) == Outcome::Rendered
        );
    }

    #[test]
    fn glyph_uploads_cover_dirty_pixels_without_sending_the_whole_atlas() {
        let pixels = [0u8; 4096];
        let images = Images {
            wallpaper: &[],
            changed: false,
            glyphs: &pixels,
            glyph_dirty: Some([1, 0, 5, 2]),
            sprites: &[],
            sprite_dirty: None,
        };
        let mut spans = Vec::new();
        images.aligned_uploads(|offset, bytes| {
            spans.push((offset - super::super::GLYPHS, bytes.len()))
        });
        assert_eq!(spans, [(0, 8), (2048, 8)]);
    }
}
