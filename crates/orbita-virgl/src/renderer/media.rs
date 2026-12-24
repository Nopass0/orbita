//! Reserve at most one atlas allocation per active moving picture. A decoded
//! frame is uploaded at source resolution and the host sampler stretches it.
//! Replacing the image must never change another quad already in this batch.
use super::{GpuRenderer, Instance, SPRITE_ATLAS};
use orbita_ui::gfx::PreviewDraw;

pub(super) struct Slot {
    owner: Option<u64>,
    identity: usize,
    region: [u32; 4],
    radius: u16,
    pub used: bool,
}

pub(super) fn needs_slot(photo: &PreviewDraw) -> bool {
    photo.stream.is_some() || photo.card[2] > 1024 || photo.card[3] > 640
}

fn extent(photo: &PreviewDraw, count: usize) -> (u32, u32, u16) {
    let mut columns = 1;
    while columns * columns < count.min(8192) {
        columns += 1;
    }
    let rows = count.max(1).div_ceil(columns);
    let (w, h) = if photo.stream.is_some() {
        photo.image.dimensions()
    } else {
        (photo.card[2] as usize, photo.card[3] as usize)
    };
    let scale = 1f32
        .min(1920. / (w * columns) as f32)
        .min(1080. / (h * rows) as f32);
    let width = (w as f32 * scale + 0.5) as u32;
    let height = (h as f32 * scale + 0.5) as u32;
    let radius = (photo.radius as f32 * scale + 0.5) as u16;
    (width.max(1), height.max(1), radius)
}

impl GpuRenderer {
    pub(super) fn media_sprite(
        &mut self,
        inst: &Instance,
        photo: &PreviewDraw,
    ) -> Option<Instance> {
        let [x, y, width, height] = photo.card;
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return None;
        }
        let sprites = &mut self.sprites;
        let (w, h, radius) = extent(photo, sprites.stream_count);
        let matches = |slot: &Slot| slot.region[2] == w && slot.region[3] == h;
        // The same window may be drawn twice during an animation. Reuse a
        // slot touched in this pass only if its contents are already exact.
        let current = sprites.streams.iter().position(|slot| {
            matches(slot)
                && slot.owner == photo.stream
                && slot.identity == photo.identity
                && slot.radius == radius
        });
        let region = if let Some(index) = current {
            let slot = &mut sprites.streams[index];
            slot.used = true;
            slot.region
        } else {
            let vacant = sprites
                .streams
                .iter()
                .position(|slot| !slot.used && matches(slot) && slot.owner == photo.stream)
                .or_else(|| {
                    sprites
                        .streams
                        .iter()
                        .position(|slot| !slot.used && matches(slot))
                });
            let region = if let Some(index) = vacant {
                sprites.streams[index].region
            } else {
                let (u, v) = sprites.alloc(w + 2, h + 2)?;
                [u + 1, v + 1, w, h]
            };
            let [u, v, _, _] = region;
            let stride = SPRITE_ATLAS as usize;
            let start = v as usize * stride + u as usize;
            // Clear only the interior for a potential alpha source. The
            // one-texel gutter is filled from the four image edges below.
            for row in sprites.pixels[start..].chunks_mut(stride).take(h as usize) {
                row[..w as usize].fill(0);
            }
            let card = [u as i32, v as i32, w as i32, h as i32];
            let clip = [u as i32, v as i32, (u + w) as i32, (v + h) as i32];
            if !photo.image.blit_sprite(
                &mut sprites.pixels,
                (stride, stride, stride),
                card,
                clip,
                radius,
            ) {
                return None;
            }
            for row in 0..h as usize {
                let begin = start + row * stride;
                let end = begin + w as usize;
                sprites.pixels[begin - 1] = sprites.pixels[begin];
                sprites.pixels[end] = sprites.pixels[end - 1];
            }
            let last = start + (h as usize - 1) * stride;
            sprites
                .pixels
                .copy_within(start - 1..start + w as usize + 1, start - 1 - stride);
            sprites
                .pixels
                .copy_within(last - 1..last + w as usize + 1, last - 1 + stride);
            sprites.mark(u - 1, v - 1, w + 2, h + 2);
            self.stats.baked += 1;
            let slot = Slot {
                owner: photo.stream,
                identity: photo.identity,
                region,
                radius,
                used: true,
            };
            if let Some(index) = vacant {
                sprites.streams[index] = slot;
            } else {
                sprites.streams.push(slot);
            }
            region
        };
        let [u, v, w, h] = region;
        let inv = 1. / SPRITE_ATLAS as f32;
        let mut s = Instance::default();
        s.rect = [x as f32, y as f32, width as f32, height as f32];
        s.uv = [
            u as f32 * inv,
            v as f32 * inv,
            (u + w) as f32 * inv,
            (v + h) as f32 * inv,
        ];
        s.color0 = [1., 1., 1., inst.color0[3]];
        s.params[0] = 3.;
        s.clip = inst.clip;
        s.extra[0] = inst.extra[0];
        s.extra[1] = 1.;
        Some(s)
    }
}
