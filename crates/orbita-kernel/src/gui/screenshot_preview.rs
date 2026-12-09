//! Opt-in Software/GOP selection preview. No output goes to files or clipboard.

use orbita_std::println;
use orbita_ui::input::FrameInput;
use orbita_ui::screenshot::{CaptureInteraction, RegionImage, SelectionEvent, SoftwareFrame};
use orbita_ui::{Rect, Vec2};
use orbita_video::{Color, Framebuffer};

#[derive(Default)]
pub(super) struct GopSelection {
    interaction: CaptureInteraction,
    outline: Option<[Rect; 4]>,
    last_capture: Option<RegionImage>,
    active: bool,
}

impl GopSelection {
    // Returns true for a modal frame whose scene must remain frozen. Only
    // the (previous/new) outline writes to GOP; the source back stays clean.
    pub(super) fn route(&mut self, input: &mut FrameInput, fb: &mut Framebuffer, back: &[u32]) -> bool {
        let event = self.interaction.route(input);
        if event == SelectionEvent::PassThrough {
            return false;
        }
        let next = self.interaction.preview().and_then(|(a, b)| outline(a, b, input));
        if next != self.outline {
            if let Some(old) = self.outline.take() {
                super::present_gop(fb, back, input.width, &old);
            }
            if let Some(edges) = next {
                for edge in edges {
                    fb.fill_rect(
                        orbita_video::Rect::new(
                            edge.x as usize, edge.y as usize, edge.w as usize, edge.h as usize,
                        ),
                        Color::rgb(34, 211, 238),
                    );
                }
            }
            self.outline = next;
        }

        match event {
            SelectionEvent::Selecting => {
                if !self.active && self.interaction.is_active() {
                    self.active = true;
                    println!("Orbita OS: screenshot preview armed");
                }
            }
            SelectionEvent::Selected { start, end } => {
                self.active = false;
                self.last_capture = None;
                let w = input.width as usize;
                let h = input.height as usize;
                match SoftwareFrame::new(back, w, h, w)
                    .and_then(|frame| frame.capture((start.x, start.y), (end.x, end.y), input.scale))
                {
                    Ok(image) => {
                        println!("Orbita OS: screenshot preview selected {}x{}", image.width(), image.height());
                        self.last_capture = Some(image);
                    }
                    Err(_) => println!("Orbita OS: screenshot preview rejected empty or oversized area"),
                }
            }
            SelectionEvent::Cancelled => {
                self.active = false;
                println!("Orbita OS: screenshot preview cancelled");
            }
            SelectionEvent::PassThrough => {}
        }
        true
    }
}

// Use the same floor/ceil edges as the crop. Damage strips never cover the
// interior; both old and new outlines are safe for any supported GOP mode.
fn outline(a: Vec2, b: Vec2, input: &FrameInput) -> Option<[Rect; 4]> {
    let (x0, x1) = edges(a.x, b.x, input.scale, input.width)?;
    let (y0, y1) = edges(a.y, b.y, input.scale, input.height)?;
    let w = x1 - x0;
    let h = y1 - y0;
    let thickness = 2.0f32;
    let xth = thickness.min(w);
    let yth = thickness.min(h);
    Some([
        Rect::new(x0, y0, w, yth),
        Rect::new(x0, y1 - yth, w, yth),
        Rect::new(x0, y0, xth, h),
        Rect::new(x1 - xth, y0, xth, h),
    ])
}

fn edges(a: f32, b: f32, scale: f32, limit: u32) -> Option<(f32, f32)> {
    let a = a * scale;
    let b = b * scale;
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let low = a.min(b).max(0.0);
    let high = a.max(b).min(limit as f32);
    (high > low).then_some((orbita_ui::math::floor(low), orbita_ui::math::ceil(high)))
}
