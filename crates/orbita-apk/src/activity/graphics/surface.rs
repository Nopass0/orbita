//! The native compositor consumes premultiplied ARGB words. tiny-skia sees
//! BGRA bytes as RGBA on the two little-endian targets, so swap red and blue
//! once in the brush instead of converting every frame.
use super::*;
use tiny_skia::{
    FillRule, Paint, Path, PixmapMut, PixmapPaint, PixmapRef, Rect, Stroke, Transform,
};

/// One mutable Android bitmap, isolated from the camera and picker stores.
/// A retained pixel snapshot is immutable for as long as it is displayed.
#[derive(Clone)]
pub struct CanvasBitmap {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pixels: Arc<Vec<u32>>,
}

impl CanvasBitmap {
    pub const MAX_PIXELS: usize = 65536;
    pub const MAX_EDGE: usize = 1024;

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Premultiplied ARGB, shared with the compositor until the next write.
    pub fn pixels(&self) -> Arc<Vec<u32>> {
        self.pixels.clone()
    }

    pub(super) fn new(w: i32, h: i32, event: &mut Event) -> Result<Self> {
        let width = usize::try_from(w).map_err(|_| Bad)?;
        let height = usize::try_from(h).map_err(|_| Bad)?;
        let count = width.checked_mul(height).ok_or(Error::Budget)?;
        if count == 0 || count > Self::MAX_PIXELS || width.max(height) > Self::MAX_EDGE {
            return Err(Error::Budget);
        }
        event.charge(count)?;
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(count).map_err(|_| Error::Budget)?;
        buffer.resize(count, 0);
        Ok(Self {
            width,
            height,
            pixels: Arc::new(buffer),
        })
    }

    pub(super) fn writable(&mut self, event: &mut Event) -> Result<&mut [u32]> {
        if Arc::get_mut(&mut self.pixels).is_none() {
            event.charge(self.pixels.len())?;
            let mut next = Vec::new();
            next.try_reserve_exact(self.pixels.len())
                .map_err(|_| Error::Budget)?;
            next.extend_from_slice(&self.pixels);
            self.pixels = Arc::new(next);
        }
        Ok(Arc::get_mut(&mut self.pixels).ok_or(Bad)?.as_mut_slice())
    }

    fn pixmap(&mut self, event: &mut Event) -> Result<PixmapMut<'_>> {
        if !cfg!(target_endian = "little") {
            return Err(Error::Framework);
        }
        let (w, h) = (self.width as u32, self.height as u32);
        PixmapMut::from_bytes(bytemuck::cast_slice_mut(self.writable(event)?), w, h).ok_or(Bad)
    }

    fn index(&self, x: i32, y: i32) -> Result<usize> {
        let x = usize::try_from(x).map_err(|_| Bad)?;
        let y = usize::try_from(y).map_err(|_| Bad)?;
        if x >= self.width || y >= self.height {
            return Err(Bad);
        }
        Ok(y * self.width + x)
    }

    pub(in crate::activity) fn pixel(&self, x: i32, y: i32) -> Result<i32> {
        let raw = self.pixels[self.index(x, y)?];
        Ok(super::super::bitmap::straight(raw))
    }

    pub(super) fn set(&mut self, x: i32, y: i32, color: u32, event: &mut Event) -> Result<()> {
        let index = self.index(x, y)?;
        event.charge(1)?;
        self.writable(event)?[index] = premultiply(color);
        Ok(())
    }
    pub(super) fn erase(&mut self, color: u32, event: &mut Event) -> Result<()> {
        event.charge(self.pixels.len())?;
        self.writable(event)?.fill(premultiply(color));
        Ok(())
    }
    pub(super) fn over(&mut self, color: u32, event: &mut Event) -> Result<()> {
        event.charge(self.pixels.len())?;
        let box_ = Rect::from_xywh(0., 0., self.width as f32, self.height as f32).ok_or(Bad)?;
        self.pixmap(event)?
            .fill_rect(box_, &paint(color, false), Transform::identity(), None);
        Ok(())
    }

    pub(super) fn blit(
        &mut self,
        other: &CanvasBitmap,
        (x, y): (f32, f32),
        alpha: u8,
        transform: Transform,
        event: &mut Event,
    ) -> Result<()> {
        if !matrix::drawable(transform) {
            return Ok(());
        }
        let map = transform.pre_translate(x, y);
        let bounds = Rect::from_xywh(0., 0., other.width as f32, other.height as f32)
            .and_then(|b| b.transform(map))
            .ok_or(Bad)?;
        let w = bounds.width().min(self.width as f32) as usize + 1;
        let h = bounds.height().min(self.height as f32) as usize + 1;
        event.charge(other.pixels.len().max(w * h))?;
        let image = PixmapRef::from_bytes(
            bytemuck::cast_slice(&other.pixels),
            other.width as u32,
            other.height as u32,
        )
        .ok_or(Bad)?;
        let options = PixmapPaint {
            opacity: f32::from(alpha) / 255.,
            ..Default::default()
        };
        self.pixmap(event)?
            .draw_pixmap(0, 0, image, &options, map, None);
        Ok(())
    }

    pub(super) fn shape(
        &mut self,
        path: Path,
        ink: Brush,
        ts: Transform,
        event: &mut Event,
    ) -> Result<()> {
        if !matrix::drawable(ts) {
            return Ok(());
        }
        let stroke = matches!(ink.style, D::Stroke | D::Both);
        let fill = matches!(ink.style, D::Fill | D::Both);
        let thickness = ink.width.max(1.);
        let b = path.bounds().transform(ts).ok_or(Bad)?;
        let margin = if stroke {
            thickness * matrix::extent(ts) * 2. + 2.
        } else {
            2.
        };
        let w = (b.width() + 2. * margin).min(self.width as f32) as usize + 1;
        let h = (b.height() + 2. * margin).min(self.height as f32) as usize + 1;
        // Charge both passes, including the scan-line cost of complex or
        // mostly clipped paths. A tiny bitmap cannot buy arbitrary geometry.
        let passes = usize::from(stroke) + usize::from(fill);
        event.charge(passes * (w * h + path.len() * (h + 8)))?;
        let brush = paint(ink.color, ink.aa);
        let mut dst = self.pixmap(event)?;
        if fill {
            dst.fill_path(&path, &brush, FillRule::Winding, ts, None);
        }
        if stroke {
            let style = Stroke {
                width: thickness,
                line_cap: ink.cap,
                line_join: ink.join,
                ..Default::default()
            };
            dst.stroke_path(&path, &brush, &style, ts, None);
        }
        Ok(())
    }
}

fn paint(color: u32, aa: bool) -> Paint<'static> {
    let [a, r, g, b] = color.to_be_bytes();
    let mut brush = Paint {
        anti_alias: aa,
        ..Default::default()
    };
    brush.set_color_rgba8(b, g, r, a);
    brush
}

fn premultiply(color: u32) -> u32 {
    let [a, r, g, b] = color.to_be_bytes();
    let channel = |c| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
    u32::from_be_bytes([a, channel(r), channel(g), channel(b)])
}
