//! Paint a trusted control first for input routing and composite it last.
//! Only move the short control list. The page and its image/video commands
//! stay in place. Paths and glyphs still use the frame's single atlas.
use super::*;
use crate::gfx::PreviewDraw;
use alloc::boxed::Box;

#[derive(Default)]
pub(crate) struct Overlay {
    instances: Vec<Instance>,
    batches: Vec<Batch>,
    previews: Vec<PreviewDraw>,
}

impl Overlay {
    fn swap(&mut self, frame: &mut Frame) {
        core::mem::swap(&mut self.instances, &mut frame.instances);
        core::mem::swap(&mut self.batches, &mut frame.batches);
        core::mem::swap(&mut self.previews, &mut frame.previews);
    }
}

impl Painter {
    /// Temporarily record into reusable buffers. Clips, alpha, transforms,
    /// glyphs and icon segments already have their final frame coordinates.
    pub(crate) fn begin_overlay(&mut self) -> Box<Overlay> {
        self.close_batch();
        let mut layer = self.overlays.take().unwrap_or_default();
        layer.swap(&mut self.frame);
        self.batch_start = 0;
        layer
    }

    /// Resume normal painting. Keeping overlays out of the page's display
    /// list also keeps them out of every backdrop capture made by that page.
    pub(crate) fn suspend_overlay(&mut self, layer: &mut Overlay) {
        self.close_batch();
        layer.swap(&mut self.frame);
        self.batch_start = self.frame.instances.len() as u32;
    }

    /// Append once, preserving the individual blur groups and preview indices.
    pub(crate) fn finish_overlay(&mut self, mut layer: Box<Overlay>) {
        self.close_batch();
        let base = self.frame.instances.len();
        for batch in &mut layer.batches {
            batch.start += base as u32;
            batch.end += base as u32;
        }
        for preview in &mut layer.previews {
            preview.position += base;
        }
        self.frame.instances.append(&mut layer.instances);
        self.frame.batches.append(&mut layer.batches);
        self.frame.previews.append(&mut layer.previews);
        self.batch_start = self.frame.instances.len() as u32;
        self.overlays = Some(layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_samples_completed_page_without_moving_the_page_batches() {
        let mut p = Painter::new();
        for _ in 0..2 {
            p.begin_frame(320, 720, 1., Color::BLACK);
            let bar = Rect::new(32., 635., 256., 54.);
            let full = p.screen;
            p.rect(full, 0., Paint::Solid(Color::BLACK));
            let mut layer = p.begin_overlay();
            p.lens(bar, 27., [Color::WHITE.fade(0.4); 2], 0.8);
            p.lens(Rect::new(4., 635., 23., 23.), 10., [Color::WHITE; 2], 1.);
            p.suspend_overlay(&mut layer);
            p.rect(full, 0., Paint::Solid(Color::rgb_hex(0xba2113)));
            p.finish_overlay(layer);
            p.rect(bar, 0., Paint::Solid(Color::WHITE));
            let f = p.end_frame();
            assert_eq!(f.instances.len(), 5);
            assert_eq!(f.batches.len(), 4);
            assert_eq!(f.batches.iter().filter(|b| b.capture != 0).count(), 1);
            let glass = &f.batches[2];
            assert_eq!((glass.start, glass.end, glass.capture), (2, 4, 1));
            assert_eq!(f.batches[3].start, 4);
            assert!(
                f.batches
                    .windows(2)
                    .all(|pair| pair[0].end == pair[1].start)
            );
        }
    }
}
