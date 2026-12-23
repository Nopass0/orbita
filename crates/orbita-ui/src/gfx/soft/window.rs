//! Retain the opaque foreground surface in window coordinates. A moving
//! shadow, rounded corners and desktop overlays still sample the live scene.
use super::{Frame, Kind, Rect, Rows, Vec, inst_bounds, inst_hash, math};
use core::ops::Range;

#[derive(Clone, Copy)]
struct Command {
    key: u64,
    bounds: Rect,
}

pub(super) struct Surface {
    pub start: usize,
    pub end: usize,
    rect: Rect,
    pub(super) opaque: Rect,
    corner: usize,
    content: Vec<Command>,
}

impl Surface {
    pub(super) fn pixels(&self) -> usize {
        self.rect.w as usize * self.rect.h as usize
    }

    pub fn identify(frame: &Frame) -> Option<Self> {
        let range = frame.foreground.as_ref()?;
        let start = range.start;
        let commands = frame.instances.get(range.clone())?;
        if commands.len() < 2 || commands[0].params[0] != Kind::Shadow as u32 as f32 {
            return None;
        }
        let first = frame.previews.partition_point(|p| p.position < start);
        let mut photos = frame.previews[first..].iter().peekable();
        // The shadow and the opaque base must be genuine primitives.
        if photos.peek().is_some_and(|p| p.position < start + 2) {
            return None;
        }
        let fill = &commands[1];
        let [x, y, w, h] = fill.rect;
        let rect = Rect::new(x, y, w, h);
        if fill.params[0] != Kind::Rect as u32 as f32
            || fill.color0[3] != 1.
            || fill.params[1] != 0.
            || fill.grad0[0] != 0.
            || fill.extra[3] != 0.
            || fill.extra[0] != 0.
            || inst_bounds(fill) != rect
            || !fill
                .rect
                .iter()
                .all(|&v| (0.0..=65_536.).contains(&v) && math::floor(v) == v)
            || rect.right() > frame.width as f32
            || rect.bottom() > frame.height as f32
            || w * h > super::MAX_CACHE_PIXELS as f32
            || w < 32.
            || h < 32.
        {
            return None;
        }
        let corner = math::ceil(fill.radii.iter().copied().fold(0., math::max)) as usize + 2;
        if corner > w.min(h) as usize / 2 {
            return None;
        }
        let mut content = Vec::new();
        content.try_reserve_exact(commands.len()).ok()?;
        for (offset, mut inst) in commands[1..].iter().copied().enumerate() {
            let photo = photos.next_if(|p| p.position == start + 1 + offset);
            let bounds = photo.map_or_else(|| inst_bounds(&inst), |p| super::photo_bounds(&inst, p));
            if !bounds.is_empty()
                && (bounds.x < x
                    || bounds.y < y
                    || bounds.right() > rect.right()
                    || bounds.bottom() > rect.bottom())
            {
                return None;
            }
            let kind = inst.params[0] as u32;
            if kind == Kind::Backdrop as u32 {
                return None;
            }
            inst.rect[0] -= x;
            inst.rect[1] -= y;
            let [a, b, c, d] = inst.clip;
            inst.clip = if inst.extra[0] == 0.
                && a <= x
                && b <= y
                && c >= rect.right()
                && d >= rect.bottom()
            {
                [0., 0., w, h]
            } else {
                [a - x, b - y, c - x, d - y]
            };
            if kind == Kind::Shadow as u32 {
                inst.grad0[0] -= x;
                inst.grad0[1] -= y;
            }
            if kind == Kind::Shadow as u32
                || kind == Kind::Path as u32
                || kind == Kind::Noise as u32
            {
                inst.uv[0] -= x;
                inst.uv[1] -= y;
            }
            if (kind == Kind::Rect as u32 || kind == Kind::Path as u32) && inst.grad0[0] != 0. {
                inst.grad0[1] -= x;
                inst.grad0[2] -= y;
                if inst.grad0[0] == 1. {
                    inst.grad1[0] -= x;
                    inst.grad1[1] -= y;
                }
            }
            let mut key = inst_hash(&inst, &frame.segments);
            if let Some(p) = photo {
                key = super::photo_hash(key, p, (x as i32, y as i32));
            }
            content.push(Command {
                key,
                bounds: Rect::new(bounds.x - x, bounds.y - y, bounds.w, bounds.h),
            });
        }
        Some(Self {
            start,
            end: range.end,
            rect,
            opaque: super::flat_rect_core(fill, rect).unwrap_or(Rect::ZERO),
            corner,
            content,
        })
    }
}

#[derive(Default)]
pub(super) struct Cache {
    content: Vec<Command>,
    atlas: u32,
    rows: Range<usize>,
    pixels: Vec<u32>,
    pub(super) hits: usize,
    pub(super) misses: usize,
}

impl Cache {
    // A subpixel icon position or a changing clock can alter just a few
    // primitives during translation. Replay their old and new bounds on top
    // of the opaque fill. Leave translucent corner pixels to the normal pass.
    fn repair(&self, s: &Surface, first: usize, end: usize) -> Option<Rect> {
        if self.content.len() != s.content.len() || self.content[0].key != s.content[0].key {
            return None;
        }
        let band = Rect::new(0., first as f32, s.rect.w, (end - first) as f32);
        let mut dirty = Rect::ZERO;
        for (old, new) in self.content.iter().zip(&s.content) {
            if old.key == new.key {
                continue;
            }
            for bounds in [old.bounds, new.bounds] {
                if bounds.is_empty() {
                    continue;
                }
                let r = super::snap_out(bounds.inset(-1.)).intersect(&band);
                if r.is_empty() {
                    continue;
                }
                dirty = if dirty.is_empty() { r } else { dirty.union(&r) };
            }
        }
        let c = s.corner as f32;
        if !dirty.is_empty()
            && (dirty.w * dirty.h > band.w * band.h * 0.5
                || ((dirty.x < c || dirty.right() > s.rect.w - c)
                    && (dirty.y < c || dirty.bottom() > s.rect.h - c)))
        {
            return None;
        }
        Some(dirty)
    }

    pub fn draw(
        &mut self,
        s: &Surface,
        from: usize,
        damage: Rect,
        band: Rect,
        rows: Rows,
        atlas: u32,
        target: &mut [u32],
        mut paint: impl FnMut(&mut [u32], Rect, Range<usize>),
    ) -> bool {
        let visible = s.rect.intersect(&band);
        if visible.is_empty() || visible.intersect(&damage) != visible {
            return false;
        }
        let (x, y) = (s.rect.x as usize, s.rect.y as usize);
        let (w, h) = (s.rect.w as usize, s.rect.h as usize);
        let current = visible.y as usize - y..visible.bottom() as usize - y;
        let first = self.rows.start.max(current.start);
        let end = self.rows.end.min(current.end);
        let len = current.len() * w;
        if self
            .pixels
            .try_reserve_exact(len.saturating_sub(self.pixels.len()))
            .is_err()
            || self
                .content
                .try_reserve_exact(s.content.len().saturating_sub(self.content.len()))
                .is_err()
        {
            return false;
        }
        paint(target, damage, from..s.start + 1);
        let fill = s.start + 1..s.end;
        if first < end
            && self.atlas == atlas
            && let Some(repair) = self.repair(s, first, end)
        {
            self.hits += 1;
            for j in first..end {
                let inset = if j < s.corner || j >= h - s.corner {
                    s.corner
                } else {
                    0
                };
                let src = (j - self.rows.start) * w;
                let dst = rows.at(y + j) + x;
                target[dst + inset..dst + w - inset]
                    .copy_from_slice(&self.pixels[src + inset..src + w - inset]);
            }
            // Uncovered rows and corners depend on the desktop underneath.
            let mut patch = |dx: usize, dy: usize, right: usize, bottom: usize| {
                if dx < right && dy < bottom {
                    paint(
                        target,
                        Rect::new(
                            (x + dx) as f32,
                            (y + dy) as f32,
                            (right - dx) as f32,
                            (bottom - dy) as f32,
                        ),
                        fill.clone(),
                    );
                }
            };
            patch(0, current.start, w, first);
            patch(0, end, w, current.end);
            for (a, b) in [(first, end.min(s.corner)), (first.max(h - s.corner), end)] {
                patch(0, a, s.corner, b);
                patch(w - s.corner, a, w, b);
            }
            if !repair.is_empty() {
                patch(
                    repair.x as usize,
                    repair.y as usize,
                    repair.right() as usize,
                    repair.bottom() as usize,
                );
            }
            if self.rows == current {
                if !repair.is_empty() {
                    // Unchanged vertical extent means all rows are already
                    // cached. Refresh only the label or icon that changed.
                    let start = repair.x as usize;
                    let width = repair.w as usize;
                    for j in repair.y as usize..repair.bottom() as usize {
                        let src = rows.at(y + j) + x + start;
                        let dst = (j - current.start) * w + start;
                        self.pixels[dst..dst + width].copy_from_slice(&target[src..src + width]);
                    }
                    self.content.clone_from(&s.content);
                }
                return true;
            }
        } else {
            self.misses += 1;
            paint(target, visible, fill);
        }
        self.content.clone_from(&s.content);
        self.atlas = atlas;
        self.pixels.resize(len, 0);
        for j in current.clone() {
            let src = rows.at(y + j) + x;
            let dst = (j - current.start) * w;
            self.pixels[dst..dst + w].copy_from_slice(&target[src..src + w]);
        }
        self.rows = current;
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Color, Rect, Vec2,
        gfx::{
            Paint, Painter, Shadow,
            soft::{RasterScratch, SoftRenderer},
        },
        tokens::text,
    };
    use alloc::{vec, vec::Vec};

    #[test]
    fn translated_photos_reuse_only_matching_media_in_each_band() {
        use crate::gfx::bitmap::BitmapWallpaper;
        use alloc::sync::Arc;

        let (w, h, split, stride) = (478, 252, 127, 489);
        let mut renderer = SoftRenderer::new(w, h);
        let mut pixels = vec![42; stride * h as usize];
        let mut expected = pixels.clone();
        let mut upper = RasterScratch::default();
        let mut lower = RasterScratch::default();
        let mut p = Painter::new();
        let images = [11u8, 137].map(|seed| {
            let rgb: Vec<_> = (0..88 * 46 * 3).map(|n| seed.wrapping_add(n as u8)).collect();
            Arc::new(BitmapWallpaper::from_rgb24(88, 46, &rgb).unwrap())
        });

        for (i, gen_id) in [0, 0, 0, 0, 1, 1, 2, 0, 0].into_iter().enumerate() {
            let x = 21. + 9. * i as f32;
            let y = 14. + (i % 3) as f32;
            let win = Rect::new(x, y, 345., 212.);
            p.begin_frame(w, h, 1., Color::BLACK);
            p.rect(p.screen, 0., Paint::linear(38., Color::BLACK, Color::WHITE));
            let start = p.instance_count();
            p.shadow(win, 12., Shadow::new(0., 4., 12., -4., Color::BLACK));
            p.rect(win, 12., Paint::Solid(Color::WHITE));
            p.push_clip(Rect::new(x + 6., y + 9.25, 328., 188.5), 0.);
            let card = Rect::new(x + 7.5, y + 3.5, 330.5, 200.5);
            if gen_id == 2 {
                p.rect(card, 11., Paint::Solid(Color::BLACK));
            } else {
                p.media_card(card, 11., Color::BLACK, (gen_id, images[gen_id].clone()));
            }
            p.pop_clip();
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            let (top, bottom) = pixels.split_at_mut(stride * split);
            renderer.paint_rows(frame, atlas, &damage, 0, top, stride, &mut upper);
            renderer.paint_rows(frame, atlas, &damage, split, bottom, stride, &mut lower);
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, stride);
            let mismatch = pixels.iter().zip(&expected).position(|(a, b)| a != b);
            assert!(mismatch.is_none(), "frame {i}, pixel {mismatch:?}");
        }
        for scratch in [&mut upper, &mut lower] {
            let (hits, misses) = scratch.take_window_stats();
            assert!(hits >= 4 && misses >= 3, "hits {hits} misses {misses}");
        }
    }

    #[test]
    fn fractional_icon_stroke_keeps_coverage_while_crossing_pixel_512() {
        use crate::{icons::Icon, tokens::DARK};
        let mut painter = Painter::new();
        let mut first = Vec::new();
        for x in [477, 501, 505] {
            painter.begin_frame(540, 25, 1., Color::rgb_hex(0x2e5de0));
            painter.icon(
                Icon::IImage,
                Rect::new(x as f32 + 0.34, 5.5, 15., 15.),
                Color::WHITE,
                &DARK,
                1.,
            );
            painter.end_frame();
            let mut pixels = vec![0; 540 * 25];
            SoftRenderer::new(540, 25).render(
                painter.frame(),
                &painter.fonts.atlas,
                &mut pixels,
                540,
            );
            let icon: Vec<_> = pixels
                .chunks_exact(540)
                .flat_map(|row| row[x..x + 16].iter().copied())
                .collect();
            assert!(icon.iter().any(|v| *v != icon[0]));
            if first.is_empty() {
                first = icon;
            } else {
                assert_eq!(first, icon);
            }
        }
    }

    #[test]
    fn moving_surface_repairs_old_and_new_marks_without_invalidating_the_whole_window() {
        let mut p = Painter::new();
        let (w, h) = (440usize, 239usize);
        let mut renderer = SoftRenderer::new(w as u32, h as u32);
        let mut actual = vec![0; w * h];
        let mut reference = actual.clone();
        let mut scratch = RasterScratch::default();
        for i in 0..5 {
            let x = 25. + 8. * i as f32;
            let r = Rect::new(x, 29., 301., 168.);
            p.begin_frame(w as u32, h as u32, 1., Color::BLACK);
            let start = p.instance_count();
            p.shadow(r, 16., Shadow::new(0., 4., 14., -3., Color::BLACK));
            p.rect(r, 16., Paint::Solid(Color::WHITE));
            p.rect(
                Rect::new(x + 21. + i as f32 * 12., 104., 44., 18.),
                4.,
                Paint::Solid(Color::hex(0x056973bb)),
            );
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            renderer.paint_rows(frame, atlas, &damage, 0, &mut actual, w, &mut scratch);
            SoftRenderer::new(w as u32, h as u32).render(frame, atlas, &mut reference, w);
            assert!(actual == reference);
        }
        // The initial band pass seeds the foreground. All translations,
        // including the very first one, can reuse and repair the surface.
        assert_eq!(scratch.window.hits, 4);
        assert_eq!(scratch.take_window_stats(), (4, 1));
        assert_eq!(scratch.take_window_stats(), (0, 0));
    }

    #[test]
    fn translated_surface_matches_full_replay_on_uneven_bands_and_rejects_edits() {
        let mut painter = Painter::new();
        let (width, height, split, stride) = (790, 483, 231, 797);
        let mut renderer = SoftRenderer::new(width, height);
        let mut oracle = SoftRenderer::new(width, height);
        let mut upper = RasterScratch::default();
        let mut lower = RasterScratch::default();
        let mut got = vec![42; stride * height as usize];
        let mut want = got.clone();
        for (i, (x, y)) in [
            (4., 8.),
            (12., 8.),
            (16., 8.),
            (21., 34.),
            (27., 28.),
            (32.5, 50.),
            (38., 69.),
            (42., 68.),
            (46., 65.),
        ]
        .into_iter()
        .enumerate()
        {
            let p = &mut painter;
            p.begin_frame(width, height, 1., Color::BLACK);
            let shadow = Shadow::new(0., 14., 32., -4., Color::hex(0x1a398866));
            let back = Rect::new(80., 80., 392., 272.);
            p.shadow(back, 14., shadow);
            p.rect(back, 14., Paint::linear(41., Color::WHITE, Color::BLACK));
            let start = p.instance_count();
            let panel = Rect::new(x, y, 410., 382.);
            p.shadow(panel, 18., shadow);
            p.rect(
                panel,
                18.,
                Paint::Solid(Color::hex(if i == 6 { 0x42738288 } else { 0x30577eff })),
            );
            p.noise(panel, 18., 0.04);
            p.stroke_rect(panel, 18., 1., Color::WHITE);
            p.push_clip(panel, 18.);
            p.text(
                Vec2::new(x + 24., y + 52.),
                &text::BODY_MD,
                if i == 4 { "edited" } else { "title" },
                Color::WHITE,
            );
            p.pop_clip();
            if i == 7 {
                p.backdrop(panel, 18., 8., 1.4);
            }
            p.window_surface(start);
            // A cursor above the window must never leak into the cache.
            p.rect(
                Rect::new(x + 40., 75., 9., 14.),
                2.,
                Paint::Solid(Color::WHITE),
            );
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            oracle.force_full = true;
            oracle.render(frame, atlas, &mut want, stride);
            let damage = renderer.prepare_frame(frame, atlas);
            if (5..=7).contains(&i) {
                assert!(renderer.foreground.is_none());
            }
            let (a, b) = got.split_at_mut(split * stride);
            renderer.paint_rows(frame, atlas, &damage, 0, a, stride, &mut upper);
            renderer.paint_rows(frame, atlas, &damage, split, b, stride, &mut lower);
            if let Some(off) = got.iter().zip(&want).position(|(a, b)| a != b) {
                panic!(
                    "step {i}, pixel ({}, {}) got {:x} expected {:x}",
                    off % stride,
                    off / stride,
                    got[off],
                    want[off]
                );
            }
        }
        assert!(upper.window.hits >= 2 && lower.window.hits >= 2);
    }
}
