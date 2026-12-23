//! Retain the opaque foreground surface in window coordinates. A moving
//! shadow, rounded corners and desktop overlays still sample the live scene.
use super::{Frame, Kind, Rect, Rows, Vec, inst_bounds, inst_hash, math};
use core::ops::Range;

#[derive(Clone, Copy)]
struct Command {
    key: u64,
    bounds: Rect,
}

// Changing distant controls (for example a title glyph and a sidebar
// switch) must not dirty every pixel between them. Keep a small, bounded
// set of regions on the stack. A miss can still use the full replay.
#[derive(Default)]
pub(super) struct Repairs {
    regions: [Rect; 4],
    count: usize,
}

impl Repairs {
    pub(super) fn add(&mut self, r: Rect) {
        let area = |r: Rect| r.w * r.h;
        let mut best = (0, f32::MAX);
        for (i, &old) in self.regions[..self.count].iter().enumerate() {
            let extra = area(old.union(&r)) - area(old) - area(r);
            if extra < best.1 { best = (i, extra); }
        }
        if self.count < self.regions.len() && best.1 > 512. {
            self.regions[self.count] = r;
            self.count += 1;
        } else {
            let old = &mut self.regions[best.0];
            *old = old.union(&r);
        }
    }

    pub(super) fn areas(&self) -> &[Rect] { &self.regions[..self.count] }
}

// For insertions and deletions retain the matching ends. Relative order
// within the middle may have changed, so replay both entire middle spans.
pub(super) fn changed_spans<T>(
    old: &[T],
    new: &[T],
    same: impl Fn(&T, &T) -> bool,
) -> (Range<usize>, Range<usize>) {
    let first = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
    let tail = old[first..].iter().rev().zip(new[first..].iter().rev())
        .take_while(|(a, b)| same(a, b)).count();
    (first..old.len() - tail, first..new.len() - tail)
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
    width: usize,
    pixels: Vec<u32>,
    #[cfg(test)]
    written: usize,
    pub(super) hits: usize,
    pub(super) misses: usize,
}

impl Cache {
    // At a band boundary the scanlines just exposed by a translation
    // are still in the neighbouring ring. Both rings must describe the
    // same old commands. draw() then validates them against the new ones,
    // repairs changed pixels and repaints translucent corners as usual.
    fn take_edge(
        &mut self,
        donor: &Self,
        current: Range<usize>,
        from_above: bool,
        budget: usize,
    ) -> usize {
        let edge = if from_above
            && current.start < self.rows.start && self.rows.start < current.end
            && current.end <= self.rows.end
        {
            current.start..self.rows.start
        } else if !from_above
            && self.rows.start <= current.start && current.start < self.rows.end
            && self.rows.end < current.end
        {
            self.rows.end..current.end
        } else {
            return 0;
        };
        let w = self.width;
        if w == 0 || w != donor.width || self.atlas != donor.atlas
            || donor.rows.start > edge.start || donor.rows.end < edge.end
            || current.len() > self.pixels.len() / w || edge.len() > budget / w
            || self.content.len() != donor.content.len()
            || !self.content.iter().zip(&donor.content).all(|(a, b)| a.key == b.key)
        {
            return 0;
        }
        let slots = self.pixels.len() / w;
        let source_slots = donor.pixels.len() / w;
        let count = edge.len();
        for j in edge {
            let src = (j % source_slots) * w;
            let dst = (j % slots) * w;
            self.pixels[dst..dst + w].copy_from_slice(&donor.pixels[src..src + w]);
        }
        self.rows = current;
        count
    }

    // Window-local row j always lives in slot j % capacity. During vertical
    // motion the visible rows form a sliding interval. Its two ends can
    // wrap, but no two rows in that interval share a slot. Populate new
    // rows only after reading all the old ones needed by this frame.
    fn save(
        &mut self,
        target: &[u32],
        rows: Rows,
        (x, y): (usize, usize),
        vertical: Range<usize>,
        horizontal: Range<usize>,
    ) {
        if vertical.is_empty() || horizontal.is_empty() { return; }
        let slots = self.pixels.len() / self.width;
        let start = horizontal.start;
        let count = horizontal.len();
        for j in vertical {
            let src = rows.at(y + j) + x + start;
            let dst = (j % slots) * self.width + start;
            self.pixels[dst..dst + count].copy_from_slice(&target[src..src + count]);
            #[cfg(test)]
            { self.written += count; }
        }
    }

    // A subpixel icon position or a changing clock can alter just a few
    // primitives during translation. Replay their old and new bounds on top
    // of the opaque fill. Leave translucent corner pixels to the normal pass.
    fn repair(&self, s: &Surface, first: usize, end: usize) -> Option<Repairs> {
        if self.content.first()?.key != s.content.first()?.key {
            return None;
        }
        let band = Rect::new(0., first as f32, s.rect.w, (end - first) as f32);
        let mut dirty = Repairs::default();
        let mut add = |bounds: Rect| {
            if bounds.is_empty() { return; }
            let r = super::snap_out(bounds.inset(-1.)).intersect(&band);
            if !r.is_empty() { dirty.add(r); }
        };
        if self.content.len() == s.content.len() {
            for (old, new) in self.content.iter().zip(&s.content) {
                if old.key != new.key {
                    add(old.bounds);
                    add(new.bounds);
                }
            }
        } else {
            let (old, new) = changed_spans(&self.content, &s.content, |a, b| a.key == b.key);
            for cmd in self.content[old].iter().chain(&s.content[new]) { add(cmd.bounds); }
        }
        let area: f32 = dirty.areas().iter().map(|r| r.w * r.h).sum();
        if area > band.w * band.h * 0.5 {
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
        let slots = if self.width == w { self.pixels.len() / w } else { 0 };
        // Grow the two partial boundary bands in small increments. The
        // upper bound is still one window-width strip per visible band.
        let mut capacity = if slots < current.len() {
            (current.len() + 15).min(h).min(band.h as usize)
        } else { slots };
        if self.pixels.try_reserve_exact((capacity * w).saturating_sub(self.pixels.len())).is_err() {
            capacity = current.len();
            if self.pixels.try_reserve_exact((capacity * w).saturating_sub(self.pixels.len())).is_err() {
                return false;
            }
        }
        if self.content.try_reserve_exact(s.content.len().saturating_sub(self.content.len())).is_err() {
            return false;
        }
        paint(target, damage, from..s.start + 1);
        let fill = s.start + 1..s.end;
        if slots != 0 && first < end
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
                let src = (j % slots) * w;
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
            for r in repair.areas() {
                let (l, t, right, bottom) = (r.x as usize, r.y as usize,
                    r.right() as usize, r.bottom() as usize);
                // Translucent corners were already replayed over the lower
                // scene. Repair only the opaque core, even if a changed
                // primitive straddles both the corner and a straight edge.
                let (a, b) = (l.max(s.corner), right.min(w - s.corner));
                patch(a, t, b, bottom.min(s.corner));
                patch(l, t.max(s.corner), right, bottom.min(h - s.corner));
                patch(a, t.max(h - s.corner), b, bottom);
            }
            if slots == capacity {
                self.save(target, rows, (x, y), current.start..first, 0..w);
                self.save(target, rows, (x, y), end..current.end, 0..w);
                for r in repair.areas() {
                    self.save(target, rows, (x, y), r.y as usize..r.bottom() as usize,
                              r.x as usize..r.right() as usize);
                }
                if self.rows != current || !repair.areas().is_empty() || self.content.len() != s.content.len() {
                    self.content.clone_from(&s.content);
                }
                self.rows = current;
                return true;
            }
        } else {
            self.misses += 1;
            paint(target, visible, fill);
        }
        self.content.clone_from(&s.content);
        self.atlas = atlas;
        self.width = w;
        self.pixels.resize(capacity * w, 0);
        self.save(target, rows, (x, y), current.clone(), 0..w);
        self.rows = current;
        true
    }
}

impl super::SoftRenderer {
    /// Reuse window scanlines that moved across worker boundaries. Call
    /// after preparing a frame and before dispatching any painters, with
    /// the same plan and top-to-bottom band order used for painting.
    /// Returns the number of window-local rows transferred. Stale or
    /// incompatible strips fall back to normal painting without allocation.
    pub fn share_window_rows<B>(
        &self,
        plan: &crate::gfx::bands::Bands,
        bands: &mut [B],
        scratch: fn(&mut B) -> &mut super::RasterScratch,
    ) -> usize {
        let Some(surface) = self.foreground.as_ref() else { return 0; };
        if bands.len() < 2 || plan.count() != bands.len()
            || plan.rows(bands.len() - 1).end != self.height as usize
        {
            return 0;
        }
        let (y, bottom) = (surface.rect.y as usize, surface.rect.bottom() as usize);
        let width = surface.rect.w as usize;
        // Bound serial work on large jumps. A small motion normally moves
        // only a few rows. No extra storage is reserved for distant jumps.
        let mut budget = 512 * 1024;
        let mut shared = 0;
        let mut transfer = |index: usize, from_above: bool| {
            let rows = plan.rows(index);
            if rows.start >= bottom || rows.end <= y { return; }
            let visible = rows.start.max(y) - y..rows.end.min(bottom) - y;
            let (upper, lower) = bands.split_at_mut(index + usize::from(!from_above));
            let top = &mut scratch(upper.last_mut().unwrap()).window;
            let next = &mut scratch(&mut lower[0]).window;
            let (dst, src) = if from_above { (next, top) } else { (top, next) };
            if dst.width != width || dst.atlas != self.atlas_gen { return; }
            let copied = dst.take_edge(src, visible, from_above, budget);
            shared += copied;
            budget -= copied * width;
        };
        // Moving down, copy the bottom edge before the band above it
        // overwrites those ring slots. Moving up needs the reverse order.
        for index in (1..plan.count()).rev() { transfer(index, true); }
        for index in 0..plan.count() - 1 { transfer(index, false); }
        shared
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
    fn vertical_motion_wraps_rows_and_writes_only_new_scanlines_in_each_direction() {
        let (width, height, first, lines, stride) = (300u32, 260u32, 100usize, 41usize, 311usize);
        let mut renderer = SoftRenderer::new(width, height);
        let mut scratch = RasterScratch::default();
        let mut painter = Painter::new();
        let mut actual = vec![42; stride * lines];
        let mut expected = vec![42; stride * height as usize];
        let mut previous = None;
        for (step, y) in [8usize, 11, 30, 54, 68, 59, 29, 11, 8, 8].into_iter().enumerate() {
            let x = 17. + step as f32 * 2.;
            let panel = Rect::new(x, y as f32, 236., 174.);
            painter.begin_frame(width, height, 1., Color::BLACK);
            let start = painter.instance_count();
            painter.shadow(panel, 9., Shadow::new(0., 4., 12., -4., Color::BLACK));
            painter.rect(panel, 9., Paint::Solid(Color::WHITE));
            for i in 0..16 {
                let stripe = Rect::new(x + 9., y as f32 + 8. + i as f32 * 10., 189., 7.);
                painter.rect(stripe, 2., Paint::Solid(Color::rgb_hex(0x0f0309 * i)));
            }
            painter.window_surface(start);
            painter.end_frame();
            let (frame, atlas) = (painter.frame(), &painter.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            scratch.window.written = 0;
            renderer.paint_rows(frame, atlas, &damage, first, &mut actual, stride, &mut scratch);
            SoftRenderer::new(width, height).render(frame, atlas, &mut expected, stride);
            assert!(actual == expected[first * stride..(first + lines) * stride], "step {step}");
            let added = previous.map_or(lines, |old| y.abs_diff(old));
            assert_eq!(scratch.window.written, 236 * added, "step {step}");
            assert_eq!(scratch.window.pixels.len(), 236 * lines);
            previous = Some(y);
        }
        assert_eq!(scratch.take_window_stats(), (9, 1));
    }

    #[test]
    fn inserting_and_removing_a_label_repairs_only_its_matching_middle_span() {
        let (w, h) = (400u32, 266u32);
        let mut renderer = SoftRenderer::new(w, h);
        let mut scratch = RasterScratch::default();
        let mut p = Painter::new();
        let mut pixels = vec![0; w as usize * h as usize];
        let mut reference = pixels.clone();
        for (i, label) in ["", "12", "102", "1", ""].into_iter().enumerate() {
            let x = 14. + 4. * i as f32;
            let rect = Rect::new(x, 19., 306., 218.);
            p.begin_frame(w, h, 1., Color::BLACK);
            let start = p.instance_count();
            p.shadow(rect, 9., Shadow::new(0., 4., 12., -4., Color::BLACK));
            p.rect(rect, 9., Paint::Solid(Color::WHITE));
            p.text(Vec2::new(x + 24., 37.), &text::BODY_MD, "012", Color::BLACK);
            p.text(Vec2::new(x + 62., 171.), &text::BODY_MD, label, Color::BLACK);
            p.rect(Rect::new(x + 14., 60., 267., 93.), 0., Paint::Solid(Color::BLACK));
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            scratch.window.written = 0;
            renderer.paint_rows(frame, atlas, &damage, 0, &mut pixels, w as usize, &mut scratch);
            SoftRenderer::new(w, h).render(frame, atlas, &mut reference, w as usize);
            assert!(pixels == reference, "step {i}");
            if i > 0 { assert!(scratch.window.written < 4096, "step {i}"); }
        }
        assert_eq!(scratch.take_window_stats(), (4, 1));
    }

    #[test]
    fn adjacent_rings_share_rows_in_both_directions_before_parallel_paint() {
        use crate::gfx::bands::Bands;

        let (w, h, stride) = (420, 763, 431);
        let mut renderer = SoftRenderer::new(w, h);
        let mut plan = Bands::new(h as usize, 2);
        let mut caches: Vec<_> = (0..plan.count()).map(|_| RasterScratch::default()).collect();
        let mut actual = vec![42; stride * h as usize];
        let mut expected = actual.clone();
        let mut p = Painter::new();
        let mut previous = 30usize;
        for (i, y) in [30usize, 34, 40, 28, 26, 29, 33, 37, 35, 29].into_iter().enumerate() {
            let x = 20. + 2. * i as f32;
            let rect = Rect::new(x, y as f32, 320., 658.);
            p.begin_frame(w, h, 1., Color::BLACK);
            p.rect(p.screen, 0., Paint::linear(34., Color::BLACK, Color::WHITE));
            let start = p.instance_count();
            p.shadow(rect, 9., Shadow::new(0., 4., 12., -4., Color::BLACK));
            p.rect(rect, 9., Paint::Solid(Color::WHITE));
            for j in 0..42 {
                let area = Rect::new(x + 9., y as f32 + 8. + j as f32 * 15., 286., 11.);
                let rgb = if j == 23 && i == 4 { 0xff8073 } else { 0x050307 * j };
                p.rect(area, 2., Paint::Solid(Color::rgb_hex(rgb)));
            }
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            plan.prepare(&damage);
            assert_eq!(renderer.share_window_rows(&plan, &mut caches[1..], |s| s), 0);
            if i == 6 { caches[1].window.atlas ^= 1; }
            if i == 8 { caches[2].window.content[3].key ^= 1; }
            let shared = renderer.share_window_rows(&plan, &mut caches, |s| s);
            let available = (plan.count() - 1) * previous.abs_diff(y);
            if i == 6 || i == 8 {
                assert!(shared < available, "incompatible neighbour at step {i}");
            } else if i <= 4 {
                assert_eq!(shared, available, "step {i}");
            }
            assert_eq!(renderer.share_window_rows(&plan, &mut caches, |s| s), 0);
            while let Some(index) = plan.claim() {
                let range = plan.rows(index);
                renderer.paint_rows(frame, atlas, &damage, range.start,
                    &mut actual[range.start * stride..range.end * stride], stride, &mut caches[index]);
            }
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, stride);
            assert!(actual == expected, "changed pixels or pitch padding at step {i}");
            previous = y;
        }
    }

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
    fn distant_edits_near_translucent_corners_never_replay_the_whole_window_twice() {
        let mut p = Painter::new();
        let (w, h) = (492usize, 298usize);
        let mut renderer = SoftRenderer::new(w as u32, h as u32);
        let mut actual = vec![0; w * h];
        let mut reference = actual.clone();
        let mut scratch = RasterScratch::default();
        for i in 0..5 {
            let dx = 20. + 5. * i as f32;
            let panel = Rect::new(dx, 29., 415., 206.);
            p.begin_frame(w as u32, h as u32, 1., Color::rgb_hex(0x2353a2));
            let start = p.instance_count();
            p.shadow(panel, 16., Shadow::new(0., 4., 14., -3., Color::BLACK));
            p.rect(panel, 16., Paint::Solid(Color::WHITE));
            let shade = Color::hex(if i % 2 == 0 { 0x80e55a70 } else { 0x2176de93 });
            for (x, y) in [(1., 1.), (385., 2.), (1., 178.), (385., 178.), (197., 107.)] {
                p.rect(Rect::new(dx + x, panel.y + y, 27., 25.), 3., Paint::Solid(shade));
            }
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            scratch.window.written = 0;
            renderer.paint_rows(frame, atlas, &damage, 0, &mut actual, w, &mut scratch);
            SoftRenderer::new(w as u32, h as u32).render(frame, atlas, &mut reference, w);
            assert!(actual == reference, "moving frame {i}");
            if i > 0 { assert!(scratch.window.written < 415 * 206 / 2); }
        }
        assert_eq!(scratch.take_window_stats(), (4, 1));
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
