use crate::{Color, Rect, Style};
use ab_glyph::{Font as _, FontRef, ScaleFont, VariableFont, point};
use std::collections::BTreeMap;

/// Packed, top-down RGB24 surface, ready for FrameView::present.
pub struct Bitmap {
    pixels: Vec<u8>,
    bounds: Rect,
}

impl Bitmap {
    /// Allocate a bounded surface. Refuse zero-sized or oversized frames.
    pub fn new(w: u16, h: u16) -> Option<Self> {
        if w == 0 || h == 0 || w > 1920 || h > 1080 {
            return None;
        }
        let size = usize::from(w) * usize::from(h) * 3;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(size).ok()?;
        pixels.resize(size, 0);
        Some(Self {
            pixels,
            bounds: Rect::new(0, 0, w, h),
        })
    }
    /// Surface dimensions.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }
    /// Borrow the packed pixels for a single submission.
    pub fn bytes(&self) -> &[u8] {
        &self.pixels
    }
    /// Mutable RGB24 scanline for application-defined painting.
    pub fn row(&mut self, y: u16) -> Option<&mut [u8]> {
        let w = usize::from(self.bounds.w) * 3;
        let p = usize::from(y) * w;
        self.pixels.get_mut(p..p + w)
    }
    /// Paint one pixel using straight alpha compositing.
    pub fn blend(&mut self, x: u16, y: u16, color: Color, alpha: u8) {
        if !self.bounds.hit(x, y) || alpha == 0 {
            return;
        }
        let p = (usize::from(y) * usize::from(self.bounds.w) + usize::from(x)) * 3;
        for (out, src) in self.pixels[p..p + 3].iter_mut().zip(color) {
            let a = u32::from(alpha);
            *out = ((a * u32::from(src) + (255 - a) * u32::from(*out) + 127) / 255) as u8;
        }
    }

    /// Fill a clipped rectangle, optionally with antialiased rounded corners.
    pub fn fill(&mut self, r: Rect, radius: u16, color: Color) {
        let end = r.right().min(self.bounds.w);
        if r.x >= end {
            return;
        }
        let radius = radius.min(r.h / 2).min(r.w / 2);
        for y in r.y..r.bottom().min(self.bounds.h) {
            let from_edge = (y - r.y).min(r.bottom() - y - 1);
            let mut dx = 0;
            if from_edge < radius {
                let rr = f32::from(radius);
                let d = rr - f32::from(from_edge) - 0.5;
                let gap = rr - (rr * rr - d * d).sqrt();
                dx = gap.ceil() as u16;
                if dx != 0 {
                    let alpha = ((f32::from(dx) - gap) * 255.) as u8;
                    self.blend(r.x.saturating_add(dx - 1), y, color, alpha);
                    self.blend(r.right() - dx, y, color, alpha);
                }
            }
            let left = r.x.saturating_add(dx);
            let right = (r.right() - dx).min(end);
            if right <= left {
                continue;
            }
            if let Some(row) = self.row(y) {
                for pixel in row[usize::from(left) * 3..usize::from(right) * 3].chunks_exact_mut(3)
                {
                    pixel.copy_from_slice(&color);
                }
            }
        }
    }
}

struct Mask {
    left: i32,
    top: i32,
    w: usize,
    alpha: Vec<u8>,
    advance: f32,
}

/// A reusable glyph mask cache. Cold glyphs are rasterized on first use
/// and clipped to their own label's rectangle at draw time.
pub struct Font {
    face: FontRef<'static>,
    cache: BTreeMap<(u16, char), Mask>,
    bytes: usize,
}

impl Font {
    /// Load the embedded typeface at the desired CSS weight.
    pub fn new(bytes: &'static [u8], weight: u16) -> Option<Self> {
        let mut face = FontRef::try_from_slice(bytes).ok()?;
        face.set_variation(b"wght", f32::from(weight.clamp(100, 900)));
        Some(Self {
            face,
            cache: BTreeMap::new(),
            bytes: 0,
        })
    }
    fn mask(&mut self, size: u16, c: char) -> &Mask {
        if self.bytes >= 2 << 20 || self.cache.len() >= 1024 {
            self.cache.clear();
            self.bytes = 0;
        }
        self.cache.entry((size, c)).or_insert_with(|| {
            let scaled = self.face.as_scaled(f32::from(size));
            let id = scaled.glyph_id(c);
            let mut glyph = scaled.scaled_glyph(c);
            glyph.position = point(0., scaled.ascent().round());
            let mut mask = Mask {
                left: 0,
                top: 0,
                w: 0,
                alpha: Vec::new(),
                advance: scaled.h_advance(id),
            };
            if let Some(shape) = self.face.outline_glyph(glyph) {
                let r = shape.px_bounds();
                let (w, h) = (r.width() as usize, r.height() as usize);
                if w > 0 && w <= 256 && h > 0 && h <= 256 {
                    mask.left = r.min.x as i32;
                    mask.top = r.min.y as i32;
                    mask.w = w;
                    mask.alpha.resize(w * h, 0);
                    shape.draw(|x, y, a| {
                        if let Some(v) = mask.alpha.get_mut(y as usize * w + x as usize) {
                            *v = (a * 255.) as u8;
                        }
                    });
                    self.bytes += w * h;
                }
            }
            mask
        })
    }

    /// Draw one text line using the resolved font size, alignment and color.
    pub fn draw(&mut self, frame: &mut Bitmap, style: Style, text: &str) {
        if !style.visible {
            return;
        }
        let size = style.font.clamp(8, 96);
        let r = style.rect;
        let mut pen = f32::from(r.x);
        if style.center {
            let width: f32 = text
                .chars()
                .take(512)
                .map(|c| self.mask(size, c).advance)
                .sum();
            pen += ((f32::from(r.w) - width) / 2.).max(0.);
        }
        let top = i32::from(r.y) + (i32::from(r.h) - i32::from(size)) / 2;
        for c in text.chars().take(512) {
            if pen >= f32::from(r.right()) {
                break;
            }
            let m = self.mask(size, c);
            for (dy, line) in m.alpha.chunks(m.w.max(1)).enumerate() {
                let y = top + m.top + dy as i32;
                if y < i32::from(r.y) || y >= i32::from(r.bottom()) {
                    continue;
                }
                for (dx, &a) in line.iter().enumerate() {
                    let x = pen.round() as i32 + m.left + dx as i32;
                    if x >= i32::from(r.x) && x < i32::from(r.right()) {
                        frame.blend(x as u16, y as u16, style.color, a);
                    }
                }
            }
            pen += m.advance;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raster_clips_corners_overflow_and_blends_channels() {
        let mut b = Bitmap::new(8, 8).unwrap();
        b.fill(Rect::new(1, 1, 6, 6), 4, [200; 3]);
        assert_eq!(&b.row(0).unwrap()[..3], &[0; 3]);
        assert_eq!(&b.row(1).unwrap()[3..6], &[0; 3]);
        b.blend(3, 3, [0; 3], 128);
        assert_eq!(&b.row(3).unwrap()[9..12], &[100; 3]);
        b.fill(Rect::new(6, 7, u16::MAX, 1), 12, [50, 60, 70]);
        assert_eq!(&b.row(7).unwrap()[21..], &[50, 60, 70]);
        assert!(b.row(8).is_none());
        assert!(Bitmap::new(u16::MAX, 1).is_none());
    }
    #[test]
    fn cyrillic_clips_and_reuses_the_same_masks() {
        let mut b = Bitmap::new(180, 32).unwrap();
        let mut font = Font::new(
            include_bytes!("../../../assets/fonts/Onest-Variable.ttf"),
            600,
        )
        .unwrap();
        let s = Style {
            color: [255; 3],
            font: 18,
            rect: Rect::new(15, 1, 90, 30),
            ..Default::default()
        };
        font.draw(&mut b, s, "Рисунок 123456789");
        let before = b.bytes().to_vec();
        let count = font.cache.len();
        b.fill(b.bounds(), 0, [0; 3]);
        font.draw(&mut b, s, "Рисунок 123456789");
        assert_eq!(b.bytes(), before);
        assert_eq!(font.cache.len(), count);
        assert!(before.iter().any(|&v| v > 160));
        assert!(
            before
                .chunks_exact(180 * 3)
                .all(|row| row[105 * 3..].iter().all(|&b| b == 0))
        );
    }
}
