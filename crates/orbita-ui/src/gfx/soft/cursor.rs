//! The pointer is a short final pass over the finished desktop. Its movement
//! invalidates only the display, never windows, wallpaper or a saved theme.

use super::{
    Atlas, Frame, Instance, Kind, Px, Rect, Rows, Vec, draw_instance, inst_bounds, inst_hash,
    snap_out,
};

/// Reusable software pointer with a bounded save-under buffer.
///
/// Extract commands from a private frame before preparing its damage. After
/// finishing the ordinary bands call [Self::prepare_display] once, then
/// [Self::draw_band] per band. Restore each band with [Self::restore_band]
/// after copying it to the display. All retained surfaces stay cursor-free.
#[derive(Default)]
pub struct CursorLayer {
    commands: Vec<Instance>,
    scratch: Vec<f32>,
    saved: Vec<u32>,
    old: Rect,
    rect: Rect,
    key: Option<u64>,
    changed: bool,
    draw: bool,
}

impl CursorLayer {
    /// Split a suffix marked by [crate::gfx::Painter::cursor_start]. If it
    /// cannot be represented exactly, leave the frame intact so the regular
    /// compositor renders the pointer along with the rest of the desktop.
    pub fn extract(&mut self, frame: &mut Frame, start: Option<usize>) {
        self.old = self.rect;
        let old_key = self.key.take();
        self.rect = Rect::ZERO;
        self.commands.clear();
        self.draw = false;
        self.key = start.and_then(|start| self.detach(frame, start));
        self.changed = self.key != old_key || self.rect != self.old;
    }

    fn detach(&mut self, frame: &mut Frame, start: usize) -> Option<u64> {
        let suffix = frame.instances.get(start..)?;
        if suffix.is_empty()
            || suffix.len() > 64
            || frame.foreground.as_ref().is_some_and(|r| r.end > start)
            || frame.previews.last().is_some_and(|p| p.position >= start)
            || frame
                .batches
                .iter()
                .any(|b| b.end as usize > start && b.cache_key != 0)
        {
            return None;
        }
        let screen = Rect::new(0., 0., frame.width as f32, frame.height as f32);
        let mut key = 0xcbf2_9ce4_8422_2325u64;
        let mut rect = Rect::ZERO;
        for inst in suffix {
            let kind = inst.params[0];
            if kind != Kind::Path as u32 as f32 && kind != Kind::Rect as u32 as f32 {
                return None;
            }
            key = (key ^ inst_hash(inst, &frame.segments)).wrapping_mul(0x0100_0000_01b3);
            let bounds = inst_bounds(inst).intersect(&screen);
            if !bounds.is_empty() {
                rect = if rect.is_empty() {
                    bounds
                } else {
                    rect.union(&bounds)
                };
            }
        }
        let rect = snap_out(rect);
        if rect.is_empty() || rect.w > 256. || rect.h > 256. {
            return None;
        }
        let len = rect.w as usize * rect.h as usize;
        self.saved
            .try_reserve_exact(len.saturating_sub(self.saved.len()))
            .ok()?;
        self.commands.try_reserve_exact(suffix.len()).ok()?;
        self.saved.resize(len, 0);
        self.commands.extend_from_slice(suffix);
        self.rect = rect;
        frame.instances.truncate(start);
        for batch in &mut frame.batches {
            batch.start = batch.start.min(start as u32);
            batch.end = batch.end.min(start as u32);
        }
        Some(key)
    }

    /// Extend the presentation damage only, after the scene has been
    /// rasterized. No copy is needed when the pointer stays over clean pixels.
    pub fn prepare_display(&mut self, damage: &mut Vec<Rect>) {
        if self.changed {
            for rect in [self.old, self.rect] {
                if !rect.is_empty() && !damage.iter().any(|d| rect.intersect(d) == rect) {
                    damage.push(rect);
                }
            }
        }
        self.draw =
            !self.rect.is_empty() && damage.iter().any(|d| !self.rect.intersect(d).is_empty());
    }

    fn part(&self, first: usize, target: &[u32], stride: usize) -> Option<Rect> {
        if !self.draw || stride == 0 || self.rect.right() > stride as f32 {
            return None;
        }
        let rows = Rect::new(
            0.,
            first as f32,
            stride as f32,
            (target.len() / stride) as f32,
        );
        let part = self.rect.intersect(&rows);
        (!part.is_empty()).then_some(part)
    }

    /// Temporarily paint the cursor over a completed band starting at
    /// screen row `first`. Save only the pixels covered by its bounds.
    pub fn draw_band(
        &mut self,
        frame: &Frame,
        atlas: &Atlas,
        first: usize,
        target: &mut [u32],
        stride: usize,
    ) {
        let Some(part) = self.part(first, target, stride) else {
            return;
        };
        let rows = Rows { first, stride };
        let width = part.w as usize;
        for y in part.y as usize..part.bottom() as usize {
            let from = rows.at(y) + part.x as usize;
            let to = (y - self.rect.y as usize) * width;
            self.saved[to..to + width].copy_from_slice(&target[from..from + width]);
        }
        for inst in &self.commands {
            let area = inst_bounds(inst).intersect(&part);
            if !area.is_empty() {
                draw_instance(
                    inst,
                    &frame.segments,
                    atlas,
                    snap_out(area),
                    target,
                    rows,
                    &|_, _| Px::default(),
                    &mut self.scratch,
                );
            }
        }
    }

    /// Restore a band after display, using the same pitch and offset as
    /// [Self::draw_band]. No read from device memory is necessary.
    pub fn restore_band(&self, first: usize, target: &mut [u32], stride: usize) {
        let Some(part) = self.part(first, target, stride) else {
            return;
        };
        let rows = Rows { first, stride };
        let width = part.w as usize;
        for y in part.y as usize..part.bottom() as usize {
            let to = rows.at(y) + part.x as usize;
            let from = (y - self.rect.y as usize) * width;
            target[to..to + width].copy_from_slice(&self.saved[from..from + width]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color,
        gfx::{
            Paint, Painter,
            soft::{RasterScratch, SoftRenderer},
        },
        icons::Icon,
        tokens::DARK,
    };
    use alloc::vec;

    #[test]
    fn pointer_moves_restore_hidden_content_and_do_not_invalidate_the_desktop() {
        let (width, height, stride, split) = (356, 157, 363, 72);
        let mut painter = Painter::new();
        let mut renderer = SoftRenderer::new(width, height);
        let mut overlay = CursorLayer::default();
        let (mut top, mut bottom) = (RasterScratch::default(), RasterScratch::default());
        let mut scene = vec![0x1b; height as usize * stride];
        let mut display = scene.clone();
        let mut oracle = scene.clone();
        for (i, (x, y, pointer)) in [
            (-4., -6., Some(Icon::CArrow)),
            (45., 62., Some(Icon::CArrow)),
            (47.25, 61.5, Some(Icon::CArrow)),
            (47.25, 61.5, Some(Icon::CArrow)),
            (47.25, 61.5, Some(Icon::CArrow)),
            (47.25, 61.5, Some(Icon::CMoveA)),
            (324., 141., Some(Icon::CText)),
            (0., 0., None),
            (0., 0., None),
        ]
        .into_iter()
        .enumerate()
        {
            painter.begin_frame(width, height, 1., Color::BLACK);
            painter.rect(
                painter.screen,
                0.,
                Paint::linear(36., Color::WHITE, Color::BLACK),
            );
            painter.rect(
                Rect::new(48., 58., 48., 39.),
                6.,
                Paint::Solid(if i < 4 {
                    Color::WHITE
                } else {
                    Color::rgb_hex(0x924e3a)
                }),
            );
            if let Some(icon) = pointer {
                let first = painter.instance_count();
                painter.icon(icon, Rect::new(x, y, 46., 46.), DARK.cursor_fill, &DARK, 1.);
                painter.cursor_from(first);
            }
            painter.end_frame();
            let mut frame = painter.frame().clone();
            let atlas = &painter.fonts.atlas;
            overlay.extract(&mut frame, painter.cursor_start());
            assert_eq!(
                overlay.key.is_some(),
                pointer.is_some(),
                "cursor in frame {i}"
            );
            let mut damage = renderer.prepare_frame(&frame, atlas);
            assert_eq!(damage.is_empty(), i != 0 && i != 4, "scene in frame {i}");
            let (a, b) = scene.split_at_mut(split * stride);
            renderer.paint_rows(&frame, atlas, &damage, 0, a, stride, &mut top);
            renderer.paint_rows(&frame, atlas, &damage, split, b, stride, &mut bottom);
            let without = scene.clone();
            overlay.prepare_display(&mut damage);
            assert_eq!(damage.is_empty(), i == 3 || i == 8, "display in frame {i}");
            let (a, b) = scene.split_at_mut(split * stride);
            overlay.draw_band(&frame, atlas, 0, a, stride);
            overlay.draw_band(&frame, atlas, split, b, stride);
            for r in &damage {
                for row in r.y as usize..r.bottom() as usize {
                    let area = row * stride + r.x as usize..row * stride + r.right() as usize;
                    display[area.clone()].copy_from_slice(&scene[area]);
                }
            }
            let (a, b) = scene.split_at_mut(split * stride);
            overlay.restore_band(0, a, stride);
            overlay.restore_band(split, b, stride);
            assert!(scene == without, "pointer left pixels behind in frame {i}");
            SoftRenderer::new(width, height).render(painter.frame(), atlas, &mut oracle, stride);
            let mismatch = oracle.iter().zip(&display).position(|(a, b)| a != b);
            assert!(mismatch.is_none(), "frame {i}, mismatch at {mismatch:?}");
        }
    }

    #[test]
    fn oversized_and_nonfinal_overlays_stay_in_the_display_list() {
        let mut painter = Painter::new();
        let mut layer = CursorLayer::default();
        painter.begin_frame(500, 300, 1., Color::BLACK);
        painter.rect(painter.screen, 0., Paint::Solid(Color::WHITE));
        painter.cursor_from(0);
        painter.end_frame();
        let mut frame = painter.frame().clone();
        layer.extract(&mut frame, painter.cursor_start());
        assert_eq!(frame.instances.len(), 1);
        assert!(layer.commands.is_empty());
        painter.rect(Rect::new(1., 1., 3., 4.), 0., Paint::Solid(Color::BLACK));
        assert_eq!(painter.cursor_start(), None);
        painter.begin_frame(200, 100, 1., Color::BLACK);
        assert_eq!(painter.cursor_start(), None);
    }
}
