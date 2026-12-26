//! Orbita Setup uses the desktop's font atlas, icons, clipping and software
//! renderer. Compose static layers once, animate two frame buffers, redraw
//! only on input, state changes, progress or an active transition.
mod actions;
mod motion;
mod pages;
mod scenery;
mod style;
mod design {
    include!(concat!(env!("OUT_DIR"), "/design.rs"));
}
use crate::{
    Error, Result,
    wizard::{Hint, Item, Page, Wizard},
};
use alloc::{format, string::String, vec::Vec};
use design::*;
pub use motion::{Animation, Sample};
use orbita_abi::appearance::{Language, Theme as Choice};
use orbita_ui::{
    Color, Rect, Vec2,
    gfx::{GlassStyle, Paint, Painter, Shadow, soft::SoftRenderer, text::Face},
    icons::Icon,
    tokens::{TextStyle, Theme, ThemeMode, text},
};
use style::*;

/// Determines whether a changed page, focus or text needs animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Character edits, progress and reduced motion.
    Immediate,
    /// A different selected button, pressed state or switch.
    Focus,
    /// Moving ahead through the setup steps.
    Forward,
    /// Returning to the previous step.
    Back,
}

/// Reusable, bounded surface. Little-endian packed BGRA, one u32 per pixel.
pub struct Screen {
    w: usize,
    h: usize,
    scale: f32,
    painter: Painter,
    soft: SoftRenderer,
    destination: Vec<u32>,
    displayed: Vec<u32>,
    source: Vec<u32>,
    hits: Vec<(Item, Rect)>,
    transition: Option<Animation>,
    pending: Option<Change>,
    first: bool,
    area: [usize; 4],
    prev_style: Option<(Choice, bool)>,
}
fn pixels(len: usize) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| Error::Memory)?;
    out.resize(len, 0);
    Ok(out)
}

impl Screen {
    /// Only tested landscape firmware modes. Refuse extreme allocations.
    pub fn new(w: usize, h: usize) -> Result<Self> {
        if !(640..=2560).contains(&w) || !(480..=1600).contains(&h) || w < h {
            return Err(Error::Unsupported);
        }
        let scale = (w as f32 / (PANEL_WIDTH + 70.))
            .min(h as f32 / (PANEL_HEIGHT + 98.))
            .min(1.65);
        Ok(Self {
            w,
            h,
            scale,
            painter: Painter::new(),
            soft: SoftRenderer::new(w as u32, h as u32),
            destination: pixels(w * h)?,
            displayed: pixels(w * h)?,
            source: pixels(w * h)?,
            hits: Vec::with_capacity(20),
            transition: None,
            pending: None,
            first: true,
            area: [0, 0, w, h],
            prev_style: None,
        })
    }
    /// Current visible pixels, after composition.
    pub fn pixels(&self) -> &[u32] {
        &self.displayed
    }
    /// Look up controls from the last rendered scene. Wait for a new
    /// pointer-down after a page change before dispatching a click.
    pub fn hit(&self, x: usize, y: usize) -> Option<Item> {
        let pos = Vec2::new(x as f32 / self.scale, y as f32 / self.scale);
        self.hits
            .iter()
            .rev()
            .find(|(_, r)| r.contains(pos))
            .map(|(item, _)| *item)
    }
    /// True while further timestamps can lead to different output.
    pub fn moving(&self) -> bool {
        self.pending.is_some() || self.transition.is_some()
    }
    /// Damage to present, as left, top, width and height.
    pub fn bounds(&self) -> [usize; 4] {
        self.area
    }

    /// Prepare the destination from actual state. Reversals always start
    /// at the pixels currently on screen, including interrupted fades.
    pub fn update(
        &mut self,
        wizard: &Wizard,
        hover: Option<Item>,
        down: Option<Item>,
        change: Change,
    ) {
        let screen = Rect::new(
            0.,
            0.,
            self.w as f32 / self.scale,
            self.h as f32 / self.scale,
        );
        let panel = screen.center_box(PANEL_WIDTH, PANEL_HEIGHT);
        let style = (wizard.prefs.theme, wizard.contrast);
        let full = self.prev_style != Some(style) || (self.moving() && self.area[2] == self.w);
        self.prev_style = Some(style);
        self.area = if full {
            [0, 0, self.w, self.h]
        } else {
            let x = (panel.x * self.scale).max(1.) as usize - 1;
            let y = (panel.y * self.scale).max(1.) as usize - 1;
            [x, y, self.w - 2 * x, self.h - 2 * y]
        };
        let colors = Palette::new(wizard);
        self.painter
            .begin_frame(self.w as u32, self.h as u32, self.scale, colors.paper);
        self.hits.clear();
        let mut canvas = Canvas {
            p: &mut self.painter,
            w: wizard,
            hits: &mut self.hits,
            hover,
            down,
            c: colors,
            panel,
            body: Rect::new(
                panel.x + RAIL_WIDTH + GUTTER,
                panel.y,
                PANEL_WIDTH - RAIL_WIDTH - 2. * GUTTER,
                PANEL_HEIGHT,
            ),
        };
        canvas.paint_shell(screen);
        canvas.content();
        self.painter.end_frame();
        let (frame, atlas) = self.painter.frame_and_atlas();
        let damage = self
            .soft
            .render(frame, atlas, &mut self.destination, self.w);
        // A single typed letter, cursor highlight or progress tick should
        // not cause a full GOP transfer. A reversal must also clear pixels
        // that differ from the last destination, so it keeps the panel.
        if !full && !self.moving() && matches!(change, Change::Focus | Change::Immediate) {
            let (mut x, mut y, mut r, mut b) = (self.w, self.h, 0, 0);
            for rect in damage {
                x = x.min((rect.x as usize).saturating_sub(1));
                y = y.min((rect.y as usize).saturating_sub(1));
                r = r.max((rect.right() as usize + 2).min(self.w));
                b = b.max((rect.bottom() as usize + 2).min(self.h));
            }
            self.area = [x, y, r.saturating_sub(x), b.saturating_sub(y)];
        }
        self.transition = None;
        let instant = wizard.prefs.reduce_motion || self.first || change == Change::Immediate;
        self.first = false;
        if instant {
            self.pending = None;
            self.displayed.copy_from_slice(&self.destination);
        } else {
            self.source.copy_from_slice(&self.displayed);
            self.pending = Some(change);
        }
    }
    /// Advance one real frame. Clock starts after static preparation, not
    /// before firmware reads or font rasterization.
    pub fn advance(&mut self, now_us: u64) {
        if let Some(change) = self.pending.take() {
            self.transition = Some(if change == Change::Focus {
                Animation::focus(now_us)
            } else {
                Animation::new(now_us, change == Change::Back, false)
            });
        }
        let Some(anim) = self.transition else { return };
        let sample = anim.sample(now_us);
        if sample.complete {
            self.displayed.copy_from_slice(&self.destination);
            self.transition = None;
            return;
        }
        let [x, y, w, h] = self.area;
        // Only the contents move inside the stationary panel.
        let left = ((self.w as f32 - PANEL_WIDTH * self.scale) * 0.5
            + (RAIL_WIDTH + 6.) * self.scale) as usize;
        let right =
            self.w - ((self.w as f32 - PANEL_WIDTH * self.scale) * 0.5 + 10. * self.scale) as usize;
        let top = ((self.h as f32 - PANEL_HEIGHT * self.scale) * 0.5 + 28. * self.scale) as usize;
        for row in y..y + h {
            let start = row * self.w;
            let src = &self.source[start..start + self.w];
            let dst = &self.destination[start..start + self.w];
            let out = &mut self.displayed[start..start + self.w];
            let state = if row >= top && row < self.h - top {
                anim.body(now_us, (row - top) as f32 / (self.h - 2 * top) as f32)
            } else {
                None
            };
            if let Some((incoming, dx, alpha)) = state {
                blend(
                    &src[x..left],
                    &dst[x..left],
                    &mut out[x..left],
                    sample.opacity as u32,
                );
                blend(
                    &src[right..x + w],
                    &dst[right..x + w],
                    &mut out[right..x + w],
                    sample.opacity as u32,
                );
                let target = if incoming { dst } else { src };
                let shift = libm::roundf(dx * self.scale) as isize;
                let a = left + shift.max(0) as usize;
                let b = right - (-shift).max(0) as usize;
                let from = a.saturating_add_signed(-shift);
                out[left..a].copy_from_slice(&target[left..a]);
                out[b..right].copy_from_slice(&target[b..right]);
                dissolve(
                    &target[from..from + (b - a)],
                    &mut out[a..b],
                    target[left],
                    alpha,
                );
            } else {
                blend(
                    &src[x..x + w],
                    &dst[x..x + w],
                    &mut out[x..x + w],
                    sample.opacity as u32,
                );
            }
        }
    }
}

#[inline]
fn dissolve(pixels: &[u32], out: &mut [u32], paper: u32, alpha: u32) {
    if alpha == 256 {
        return out.copy_from_slice(pixels);
    }
    let rb = (paper & 0xff00ff) * (256 - alpha) + 0x800080;
    let g = (paper & 0x00ff00) * (256 - alpha) + 0x8000;
    for (&c, d) in pixels.iter().zip(out) {
        *d = 0xff000000
            | ((((c & 0xff00ff) * alpha + rb) >> 8) & 0xff00ff)
            | ((((c & 0xff00) * alpha + g) >> 8) & 0xff00);
    }
}

#[inline]
fn blend(a: &[u32], b: &[u32], out: &mut [u32], k: u32) {
    let other = 256 - k;
    for ((&x, &y), v) in a.iter().zip(b).zip(out) {
        let rb = (x & 0xff00ff) * other + (y & 0xff00ff) * k + 0x800080;
        let g = (x & 0x00ff00) * other + (y & 0x00ff00) * k + 0x8000;
        *v = 0xff00_0000 | ((rb >> 8) & 0xff00ff) | ((g >> 8) & 0x00ff00);
    }
}

struct Canvas<'a> {
    p: &'a mut Painter,
    w: &'a Wizard,
    hits: &'a mut Vec<(Item, Rect)>,
    hover: Option<Item>,
    down: Option<Item>,
    c: Palette,
    panel: Rect,
    body: Rect,
}
