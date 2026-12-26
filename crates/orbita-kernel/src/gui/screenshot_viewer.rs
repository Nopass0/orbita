//! Modal presentation of one previously validated screenshot notice on GOP.

use alloc::vec::Vec;
use orbita_std::println;
use orbita_ui::input::{FrameInput, Key, Modifiers, MouseButtons};
use orbita_ui::screenshot::{CaptureBounds, CapturePreview, CloseGesture, PreviewPanel, crosshair_bounds};
use orbita_ui::Rect;
use orbita_video::{Color, Framebuffer};

#[derive(Default)]
pub(super) struct GopViewer {
    panel: Option<PreviewPanel>,
    original: Vec<u32>,
    cursor: Option<[Rect; 2]>,
    close_gesture: CloseGesture,
    escape_down: bool,
    enter_down: bool,
    closing: bool,
}

impl GopViewer {
    pub(super) fn active(&self) -> bool { self.panel.is_some() }

    /// Capture only the covered portion of the backing buffer before painting.
    /// Returns false on an unavailable viewport or failed bounded allocation.
    pub(super) fn show(
        &mut self, preview: &CapturePreview, fb: &mut Framebuffer, back: &mut [u32], w: u32, h: u32,
    ) -> bool {
        if self.active() { return false; }
        let Some(panel) = PreviewPanel::fit(preview, (w as usize, h as usize)) else { return false };
        let b = panel.bounds();
        let (pw, ph) = (b.right - b.left, b.bottom - b.top);
        let stride = w as usize;
        if stride.checked_mul(h as usize).is_none_or(|len| len > back.len()) { return false; }
        self.original.clear();
        if self.original.try_reserve_exact(pw * ph).is_err() { return false; }
        for y in b.top..b.bottom {
            self.original.extend_from_slice(&back[y * stride + b.left..y * stride + b.right]);
        }
        if panel.paint(preview, back, stride).is_err() {
            self.original.clear();
            return false;
        }
        self.close_gesture = CloseGesture::default();
        self.panel = Some(panel);
        super::present_gop(fb, back, w, &[rect(b)]);
        println!("Orbita OS: screenshot viewer opened {}x{}", panel.image().right - panel.image().left,
            panel.image().bottom - panel.image().top);
        true
    }

    /// Consume the entire frame while visible, including a close button's
    /// release and both edges of Escape or Enter, so the desktop sees neither.
    pub(super) fn route(&mut self, input: &FrameInput, fb: &mut Framebuffer, back: &mut [u32]) -> bool {
        let Some(panel) = self.panel else { return false };
        for event in &input.keys {
            match event.key {
                Key::Escape => {
                    self.escape_down = event.down;
                    self.closing |= event.down;
                }
                Key::Enter => {
                    // Close is the sole modal action. Modified Enter belongs to
                    // neither the viewer nor any window beneath the overlay.
                    self.closing |= event.down && !self.enter_down
                        && event.mods == Modifiers::default();
                    self.enter_down = event.down;
                }
                _ => {}
            }
        }
        let left = input.buttons.has(MouseButtons::LEFT);
        let bounds = panel.close();
        let inside = input.mouse.is_some_and(|p| {
            let (x, y) = (p.x * input.scale, p.y * input.scale);
            x >= bounds.left as f32 && x < bounds.right as f32
                && y >= bounds.top as f32 && y < bounds.bottom as f32
        });
        self.closing |= self.close_gesture.update(left, inside);
        if self.closing && input.buttons.0 == 0 && !self.escape_down && !self.enter_down {
            if let Some(old) = self.cursor.take() { super::present_gop(fb, back, input.width, &old); }
            let b = panel.bounds();
            let pw = b.right - b.left;
            for (row, y) in (b.top..b.bottom).enumerate() {
                let i = y * input.width as usize + b.left;
                back[i..i + pw].copy_from_slice(&self.original[row * pw..(row + 1) * pw]);
            }
            super::present_gop(fb, back, input.width, &[rect(b)]);
            self.panel = None;
            self.original.clear();
            self.closing = false;
            println!("Orbita OS: screenshot viewer closed");
            return true;
        }
        let cursor = input.mouse.and_then(|p| crosshair_bounds((p.x,p.y), input.scale,
            (input.width as usize, input.height as usize))).map(|strips| strips.map(rect));
        if self.cursor != cursor {
            if let Some(old) = self.cursor.take() { super::present_gop(fb, back, input.width, &old); }
            if let Some(strips) = cursor {
                for r in strips {
                    fb.fill_rect(orbita_video::Rect::new(r.x as usize, r.y as usize, r.w as usize, r.h as usize),
                        Color::rgb(255, 255, 255));
                }
            }
            self.cursor = cursor;
        }
        true
    }
}

fn rect(b: CaptureBounds) -> Rect {
    Rect::new(b.left as f32, b.top as f32, (b.right - b.left) as f32, (b.bottom - b.top) as f32)
}
