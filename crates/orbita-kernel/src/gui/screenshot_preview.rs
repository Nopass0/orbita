//! Software/GOP selection from a completed scene, without a persistent
//! second copy of the parallel renderer's pixel buffers.

use orbita_std::println;
use orbita_ui::input::FrameInput;
use orbita_ui::screenshot::{crosshair_bounds, CaptureBounds, CaptureInteraction, RegionImage, SelectionEvent, SoftwareFrame};
use orbita_ui::{Rect, Vec2};
use orbita_video::{Color, Framebuffer};

#[derive(Default)]
pub(super) struct GopSelection {
    interaction: CaptureInteraction,
    outline: Option<[Rect; 4]>,
    cursor: Option<[Rect; 2]>,
    last_capture: Option<RegionImage>,
    active: bool,
    submitted: bool,
}

impl GopSelection {
    pub(super) fn busy(&self) -> bool { self.submitted || self.active }
    pub(super) fn submitted(&self) -> bool { self.submitted }

    pub(super) fn arm(&mut self) {
        self.submitted = false;
        self.active = true;
        println!("Orbita OS: screenshot preview armed");
    }

    /// Consume one completed crop for the enabled destinations. Cancel queues none.
    #[cfg(any(
        feature = "screenshot-clipboard-pilot",
        all(feature = "screenshot-file-pilot", not(feature = "live-usb"))
    ))]
    pub(super) fn take_capture(&mut self) -> Option<RegionImage> {
        self.last_capture.take()
    }

    // Returns true when the modal path owns this frame. At activation the
    // callback builds one clean scene without the desktop cursor. Later
    // updates restore both old overlays before drawing either new overlay.
    pub(super) fn route(
        &mut self, input: &mut FrameInput, fb: &mut Framebuffer, back: &mut [u32],
        clean_scene: impl FnOnce(&FrameInput, &mut Framebuffer, &mut [u32]) -> bool,
    ) -> bool {
        let pointer = input.mouse;
        let event = self.interaction.route(input);
        if event == SelectionEvent::PassThrough {
            return false;
        }
        let selecting = self.interaction.is_active();
        if selecting && !self.active {
            // Coordinate is used for hover only; modal buttons, keys and
            // wheel have already been consumed by CaptureInteraction.
            input.mouse = pointer;
            let ready = clean_scene(input, fb, back);
            input.mouse = None;
            // The next poll must not consume a pointer gesture until all
            // APs have returned the clean, cursor-free recording to the BSP.
            if !ready {
                self.submitted = true;
                return true;
            }
        }
        let next = self.interaction.preview().and_then(|(a, b)| outline(a, b, input));
        let cursor = if selecting {
            pointer.and_then(|p| crosshair_bounds(
                (p.x, p.y), input.scale, (input.width as usize, input.height as usize),
            )).map(|strips| strips.map(physical_rect))
        } else {
            None
        };
        if next != self.outline || cursor != self.cursor {
            if let Some(old) = self.outline.take() {
                super::present_gop(fb, back, input.width, &old);
            }
            if let Some(old) = self.cursor.take() {
                super::present_gop(fb, back, input.width, &old);
            }
            if let Some(edges) = next {
                paint(fb, &edges, Color::rgb(34, 211, 238));
            }
            if let Some(strips) = cursor {
                paint(fb, &strips, Color::rgb(255, 255, 255));
            }
            self.outline = next;
            self.cursor = cursor;
        }

        match event {
            SelectionEvent::Selecting => {
                if !self.active && self.interaction.is_active() {
                    self.arm();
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
    let bounds = CaptureBounds::between(
        (a.x, a.y), (b.x, b.y), input.scale, (input.width as usize, input.height as usize),
    ).ok()?;
    let (x0, x1) = (bounds.left as f32, bounds.right as f32);
    let (y0, y1) = (bounds.top as f32, bounds.bottom as f32);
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

fn physical_rect(bounds: CaptureBounds) -> Rect {
    Rect::new(bounds.left as f32, bounds.top as f32,
        (bounds.right - bounds.left) as f32, (bounds.bottom - bounds.top) as f32)
}

fn paint(fb: &mut Framebuffer, strips: &[Rect], color: Color) {
    for edge in strips {
        fb.fill_rect(
            orbita_video::Rect::new(edge.x as usize, edge.y as usize, edge.w as usize, edge.h as usize),
            color,
        );
    }
}
