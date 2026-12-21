//! Reuse lower layers when a large foreground surface moves. The cache has
//! one rectangular valid region per worker, independent of the target pitch.
use super::{Frame, Kind, Rect, Rows, SoftRenderer, Vec, outside_core};
use core::ops::Range;

const MIN_AREA: f32 = 48.0 * 1024.0;
const PIXEL_BUDGET: usize = 2 * 1024 * 1024;

/// Pick a split only when at least two large shadowed surfaces overlap the
/// display list. The shadow marks where to start redrawing the front surface.
/// Nothing about its opacity, shape, position or content is assumed.
pub(super) fn stable_prefix(
    frame: &Frame,
    background: Option<(usize, usize)>,
    old: &[u64],
    new: &[u64],
) -> Option<(usize, usize)> {
    let offset = match background {
        None => 0,
        Some((0, end)) => end,
        _ => return None,
    };
    let mut layers = frame
        .instances
        .iter()
        .enumerate()
        .skip(offset)
        .rev()
        .filter(|(_, i)| {
            i.params[0] == Kind::Shadow as u32 as f32 && i.grad0[2] * i.grad0[3] >= MIN_AREA
        });
    let (end, _) = layers.next()?;
    layers.next()?;
    let count = end - offset;
    (old.get(..count)? == new.get(..count)?).then_some((end, count))
}

#[derive(Default)]
pub(super) struct Retained {
    pixels: Vec<u32>,
    order: Vec<u64>,
    valid: Rect,
    dimensions: (usize, usize, usize),
    background: (u32, Option<u32>, u32),
}

impl Retained {
    pub(super) fn compose(
        &mut self,
        renderer: &SoftRenderer,
        area: Rect,
        target: &mut [u32],
        rows: Rows,
        height: usize,
        mut paint: impl FnMut(&mut [u32], Rect, Range<usize>),
        total: usize,
    ) {
        let Some((split, count)) = renderer.layer_end else {
            self.valid = Rect::ZERO;
            paint(target, area, 0..total);
            return;
        };
        let width = renderer.width as usize;
        if area.w * area.h < MIN_AREA
            || width.saturating_mul(renderer.height as usize) > PIXEL_BUDGET
        {
            paint(target, area, 0..total);
            return;
        }
        let dimensions = (width, rows.first, height);
        let background = (
            renderer.cache_key,
            renderer.previous_clear,
            renderer.atlas_gen,
        );
        let prefix = &renderer.prev_order[..count];
        if self.dimensions != dimensions || self.background != background || self.order != prefix {
            self.valid = Rect::ZERO;
            let len = width * height;
            if self
                .pixels
                .try_reserve_exact(len.saturating_sub(self.pixels.len()))
                .is_err()
                || self
                    .order
                    .try_reserve_exact(count.saturating_sub(self.order.len()))
                    .is_err()
            {
                paint(target, area, 0..total);
                return;
            }
            self.pixels.resize(len, 0);
            self.order.clear();
            self.order.extend_from_slice(prefix);
            self.dimensions = dimensions;
            self.background = background;
        }
        let overlap = area.intersect(&self.valid);
        let copy = |rect: Rect, dst: &mut [u32], out: Rows, src: &[u32], input: Rows| {
            let (x, end) = (rect.x as usize, rect.right() as usize);
            for y in rect.y as usize..rect.bottom() as usize {
                dst[out.at(y) + x..out.at(y) + end]
                    .copy_from_slice(&src[input.at(y) + x..input.at(y) + end]);
            }
        };
        let cache_rows = Rows {
            first: rows.first,
            stride: width,
        };
        if !overlap.is_empty() {
            copy(overlap, target, rows, &self.pixels, cache_rows);
        }
        let mut fill = |rect| {
            paint(target, rect, 0..split);
            copy(rect, &mut self.pixels, cache_rows, target, rows);
        };
        if overlap.is_empty() {
            fill(area);
        } else {
            outside_core(area, overlap, fill);
        }
        self.valid = area;
        paint(target, area, split..total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color, Vec2,
        gfx::{Paint, Painter, Shadow, soft::RasterScratch},
        shell::{Wallpaper, wallpaper::PreviewCache},
        tokens::text,
    };
    use alloc::vec;

    #[test]
    fn moving_translucent_window_matches_fresh_raster_in_both_bands() {
        let (width, height, stride, split) = (900, 421, 907, 193);
        let mut painter = Painter::new();
        let mut previews = PreviewCache::default();
        let mut renderer = SoftRenderer::new(width, height);
        let mut oracle = SoftRenderer::new(width, height);
        let mut upper = RasterScratch::default();
        let mut lower = RasterScratch::default();
        let mut output = vec![7; height as usize * stride];
        let mut expected = output.clone();
        let mut reuse = 0;
        let shadow = Shadow::new(1.5, 3.5, 9., 0., Color::BLACK);
        for (step, x) in [
            80., 88.5, 112., 132., 154., 232., 310., 328., 340., 371., 375., 381.,
        ]
        .into_iter()
        .enumerate()
        {
            let p = &mut painter;
            let shifted = (3..=6).contains(&step);
            let clear = if step < 8 { Color::BLACK } else { Color::WHITE };
            p.begin_frame(width, height, 1., clear);
            if step < 10 {
                p.begin_cached(1 + u32::from(step == 7));
                p.rect(
                    p.screen,
                    0.,
                    Paint::Solid(Color::hex(if step == 7 { 0xd32f24bb } else { 0x17462dcc })),
                );
                p.end_cached();
            }
            let back = Rect::new(91., 45., 501., 331.);
            p.shadow(back, 9., shadow);
            p.rect(back, 9., Paint::linear(73., Color::BLACK, Color::WHITE));
            p.text(
                Vec2::new(264., 110.),
                &text::BODY_MD,
                if shifted { "longer" } else { "one" },
                Color::WHITE,
            );
            p.wallpaper_preview(
                Rect::new(178., 158., 240., 100.),
                6.,
                Color::BLACK,
                Wallpaper::Alpine,
                &mut previews,
            );
            if step != 5 {
                let front = Rect::new(x, 42.5 + step as f32 * 2., 396., 317.);
                p.shadow(front, 12., shadow);
                p.rect(front, 12., Paint::Solid(Color::hex(0x724fc788)));
                p.noise(front, 12., 0.03);
            }
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            oracle.force_full = true;
            oracle.render(frame, atlas, &mut expected, stride);
            let damage = renderer.prepare_frame(frame, atlas);
            if renderer.layer_end.is_some()
                && !upper.layer.valid.is_empty()
                && !lower.layer.valid.is_empty()
            {
                reuse += 1;
            }
            let (a, b) = output.split_at_mut(split * stride);
            renderer.paint_rows(frame, atlas, &damage, 0, a, stride, &mut upper);
            renderer.paint_rows(frame, atlas, &damage, split, b, stride, &mut lower);
            if let Some(i) = output.iter().zip(&expected).position(|(a, b)| a != b) {
                panic!(
                    "step {step} at ({}, {}) got {:x}, expected {:x}",
                    i % stride,
                    i / stride,
                    output[i],
                    expected[i]
                );
            }
        }
        assert!(reuse > 0, "must exercise overlapping cached bands");
    }
}
