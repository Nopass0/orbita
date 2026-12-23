//! Streaming images occupy the bottom of the existing sprite atlas.
//! Keep the top shelves for cursors, icons and thumbnails. A new video
//! frame replaces pixels in the same slot instead of evicting those icons.

use super::{SPRITE_ATLAS, Sprites};
use orbita_ui::gfx::{PreviewDraw, bitmap::media_destination};

const ICON_ROWS: u32 = 256;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    position: usize,
    identity: usize,
    rect: [u32; 4],
    radius: u16,
    ready: bool,
}

fn large(photo: &PreviewDraw) -> bool {
    let [_, _, w, h] = photo.card;
    (w > 383 || h > 239) && media_destination(w, h)
}

#[derive(Default)]
struct Layout {
    left: u32,
    used: u32,
    height: u32,
}

impl Layout {
    fn rows(&self) -> u32 {
        self.used + self.height
    }

    fn place(&mut self, photo: &PreviewDraw, divisor: u32) -> Option<Slot> {
        let [_, _, width, height] = photo.card;
        let (width, height) = (width as u32, height as u32);
        let (sw, sh) = photo.image.dimensions();
        // Never upsample an image on the CPU. Preserve cover cropping
        // and scale corners in texture space. The GPU draws the whole
        // destination rectangle, even when it exceeds one atlas edge.
        let max_w = (sw as u32).min(SPRITE_ATLAS);
        let max_h = (sh as u32).min(SPRITE_ATLAS - ICON_ROWS);
        let (num, den) = if width <= max_w && height <= max_h {
            (1, 1)
        } else if max_w * height < max_h * width {
            (max_w, width)
        } else {
            (max_h, height)
        };
        let scale = |v: u32| (v * num + den * divisor / 2) / (den * divisor);
        // A 733-row viewport becomes 1100 physical rows at 150%.
        // Preserve the exact source copy when half-pixel rounding alone
        // accounts for the aspect difference. Otherwise a 1920-wide frame
        // would be resampled to 1919 columns before the GPU scales it up.
        let native = divisor == 1
            && (sw, sh) == (max_w as usize, max_h as usize)
            && width >= max_w
            && height >= max_h
            && 2 * (width * max_h).abs_diff(height * max_w) <= max_w.max(max_h);
        let (w, h) = if native {
            (max_w, max_h)
        } else {
            (scale(width).max(1), scale(height).max(1))
        };
        if self.left + w > SPRITE_ATLAS {
            self.used += self.height + 1;
            self.height = 0;
            self.left = 0;
        }
        self.height = self.height.max(h);
        if self.rows() > SPRITE_ATLAS - ICON_ROWS {
            return None;
        }
        let rect = [self.left, SPRITE_ATLAS - self.used - h, w, h];
        self.left += w + 1;
        Some(Slot {
            position: photo.position,
            identity: photo.identity,
            rect,
            radius: scale(u32::from(photo.radius)).min(w.min(h) / 2) as u16,
            ready: false,
        })
    }
}

impl Sprites {
    /// Reserve all streams before ordinary sprite allocation. No queued
    /// vertex can then point into a slot evicted by a later video frame.
    pub(super) fn prepare_media(&mut self, photos: &[PreviewDraw]) {
        let surfaces = photos.iter().filter(|photo| large(photo));
        let count = surfaces.clone().count();
        if count == 0
            || self
                .media
                .try_reserve(count.saturating_sub(self.media.len()))
                .is_err()
        {
            self.media.clear();
            self.icon_limit = SPRITE_ATLAS;
            return;
        }
        let divisor = (0..=10).map(|s| 1u32 << s).find(|&divisor| {
            let mut probe = Layout::default();
            surfaces.clone().all(|p| probe.place(p, divisor).is_some())
        });
        let mut layout = Layout::default();
        let mut count = 0;
        if let Some(divisor) = divisor {
            for photo in surfaces {
                let Some(mut slot) = layout.place(photo, divisor) else {
                    break;
                };
                if let Some(old) = self.media.get_mut(count) {
                    slot.ready = old.ready
                        && old.identity == slot.identity
                        && old.rect == slot.rect
                        && old.radius == slot.radius;
                    *old = slot;
                } else {
                    self.media.push(slot);
                }
                count += 1;
            }
        }
        self.media.truncate(count);
        self.icon_limit = SPRITE_ATLAS - layout.rows();
        if self.next_y > self.icon_limit {
            self.reset();
        }
    }

    /// Return the slot and whether it was freshly written. Coordinates are
    /// atlas-local. Clipping, opacity and movement stay in the draw command.
    pub(super) fn stream(&mut self, photo: &PreviewDraw) -> Option<([u32; 4], bool)> {
        let index = self
            .media
            .binary_search_by_key(&photo.position, |s| s.position)
            .ok()?;
        let slot = &mut self.media[index];
        if slot.ready {
            return Some((slot.rect, false));
        }
        let [x, y, w, h] = slot.rect;
        let edge = SPRITE_ATLAS as usize;
        // Uncovered corners must not retain old pixels. With zero radius
        // every pixel is overwritten, including in the native 1:1 copy path.
        if slot.radius != 0 {
            for row in y..y + h {
                let start = (row * SPRITE_ATLAS + x) as usize;
                self.pixels[start..start + w as usize].fill(0);
            }
        }
        let card = [x as i32, y as i32, w as i32, h as i32];
        let clip = [x as i32, y as i32, (x + w) as i32, (y + h) as i32];
        if !photo.image.blit_rounded_preview(
            &mut self.pixels,
            (edge, edge, edge),
            card,
            clip,
            slot.radius,
        ) {
            return None;
        }
        slot.ready = true;
        self.mark(x, y, w, h);
        Some(([x, y, w, h], true))
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::{sync::Arc, vec, vec::Vec};
    use orbita_ui::gfx::bitmap::BitmapWallpaper;

    fn browser() -> PreviewDraw {
        let (w, h) = (1920, 733);
        let mut data = vec![255; 3 * w * h];
        data[..3].copy_from_slice(&[11, 12, 13]);
        data[3 * w * h - 3..].copy_from_slice(&[141, 13, 35]);
        PreviewDraw {
            identity: 55,
            position: 0,
            card: [0, 58, 2880, 1100],
            radius: 0,
            image: Arc::new(
                BitmapWallpaper::from_browser_rgb24(w as u64, h as u64, &data).unwrap(),
            ),
        }
    }

    #[test]
    fn video_reuses_one_slot_preserving_icons_and_exact_source_samples() {
        let mut sprites = Sprites::new();
        let icon = sprites.alloc(100, 100).unwrap();
        sprites.pixels[0] = 1234;
        let mut photo = browser();
        for i in 0..5 {
            sprites.prepare_media(core::slice::from_ref(&photo));
            let ([x, y, w, h], fresh) = sprites.stream(&photo).unwrap();
            assert!(fresh);
            assert_eq!((x, w, h), (0, 1920, 733));
            assert!(y > icon.1 + 100);
            assert_eq!(sprites.pixels[0], 1234);
            assert_eq!(sprites.pixels[(y * SPRITE_ATLAS) as usize], 0xff0b0c0d);
            assert_eq!(
                sprites.pixels[((y + h - 1) * SPRITE_ATLAS + w - 1) as usize],
                0xff8d0d23
            );
            assert_eq!(sprites.dirty.take(), Some([0, y, w, SPRITE_ATLAS]));
            assert!(sprites.scratch.is_empty());
            assert_eq!(sprites.resets, 0);
            photo.card[0] += 3;
            photo.position = 2 * i;
            sprites.prepare_media(core::slice::from_ref(&photo));
            assert!(!sprites.stream(&photo).unwrap().1);
            assert!(sprites.dirty.is_none());
            photo.identity += 1;
        }
        photo.radius = 24;
        sprites.prepare_media(core::slice::from_ref(&photo));
        let ([x, y, _, _], _) = sprites.stream(&photo).unwrap();
        assert_eq!(sprites.pixels[(y * SPRITE_ATLAS + x) as usize], 0);
        sprites.prepare_media(&[]);
        assert_eq!(sprites.icon_limit, SPRITE_ATLAS);
    }

    #[test]
    fn competing_streams_fit_in_disjoint_slots_outside_the_icon_shelves() {
        let mut sprites = Sprites::new();
        assert!(sprites.alloc(800, 1700).is_some());
        let photo = browser();
        let mut streams: Vec<_> = (0..5)
            .map(|i| {
                let mut item = photo.clone();
                item.position = i;
                item.card = if i == 2 {
                    [1, 2, 1280, 3072]
                } else {
                    [0, 58, 3440, 1341]
                };
                item
            })
            .collect();
        streams[4].card[2] = 4097;
        sprites.prepare_media(&streams);
        assert_eq!(sprites.media.len(), 4);
        assert_eq!(sprites.resets, 1);
        assert!(sprites.icon_limit >= ICON_ROWS);
        for (i, slot) in sprites.media.iter().enumerate() {
            let [x, y, w, h] = slot.rect;
            assert!(w > 0 && h > 0 && y >= sprites.icon_limit);
            assert!(x + w <= SPRITE_ATLAS && y + h <= SPRITE_ATLAS);
            for other in &sprites.media[..i] {
                let [a, b, c, d] = other.rect;
                assert!(x + w <= a || a + c <= x || y + h <= b || b + d <= y);
            }
        }
        assert!(sprites.alloc(383, 239).is_some());
        assert!(sprites.alloc(24, SPRITE_ATLAS - 1).is_none());
    }
}
