//! Single-line drawing with the same trusted fonts and em scaling as
//! Orbita UI. No font parser receives bytes from DEX or from APK files.
use super::*;
use ab_glyph::{Font, FontRef, GlyphId, ScaleFont, VariableFont, point};

type Face = Arc<FontRef<'static>>;

// Two weights each of Onest and JetBrains Mono, then the regular Han face.
// A missing glyph in the primary face is the only way to parse a fallback.
#[derive(Clone, Default)]
pub(super) struct Faces([Option<Face>; 5]);

#[derive(Clone, Copy)]
struct Placed {
    face: usize,
    id: GlyphId,
    scale: f32,
    offset: f32,
}

pub(super) struct Line {
    pub(super) width: f32,
    fonts: [Option<Face>; 3],
    glyphs: Vec<Placed>,
    missing: bool,
}

fn scale(ink: &Brush, font: &FontRef<'static>) -> Result<f32> {
    let scale = ink.size * font.height_unscaled() / font.units_per_em().ok_or(Bad)?;
    if !scale.is_finite() || !(0.5..=192.).contains(&scale) {
        return Err(Bad);
    }
    Ok(scale)
}

impl Faces {
    fn face(&mut self, source: CanvasFonts, bold: bool, kind: usize) -> Result<Face> {
        let key = match kind {
            0 | 1 => kind * 2 + usize::from(bold),
            2 => 4,
            _ => return Err(Bad),
        };
        let slot = &mut self.0[key];
        if let Some(face) = slot {
            return Ok(face.clone());
        }
        let bytes = source.0[kind].ok_or(Error::Framework)?;
        let mut font = FontRef::try_from_slice(bytes).map_err(|_| Bad)?;
        if kind != 2 {
            font.set_variation(b"wght", if bold { 700. } else { 400. });
        }
        let face = Arc::new(font);
        *slot = Some(face.clone());
        Ok(face)
    }

    pub(super) fn metrics(&mut self, source: CanvasFonts, ink: &Brush) -> Result<[f32; 3]> {
        let font = self.face(source, ink.heavy(), ink.primary())?;
        let style = font.as_scaled(scale(ink, &font)?);
        // Baseline-relative y advances are positive down in Android.
        Ok([-style.ascent(), -style.descent(), style.line_gap()])
    }

    pub(super) fn metric(&mut self, source: CanvasFonts, ink: &Brush, op: Op) -> Result<f32> {
        let metrics = self.metrics(source, ink)?;
        match op {
            Op::Ascent => Ok(metrics[0]),
            Op::Descent => Ok(metrics[1]),
            _ => Err(Bad),
        }
    }

    pub(super) fn layout(
        &mut self,
        source: CanvasFonts,
        ink: &Brush,
        text: &str,
        event: &mut Event,
    ) -> Result<Line> {
        let count = text.chars().count();
        event.glyphs = event.glyphs.checked_sub(count).ok_or(Error::Budget)?;
        if text.chars().any(char::is_control) {
            return Err(Error::Framework);
        }
        let mut line = Line {
            width: 0.,
            fonts: [
                Some(self.face(source, ink.heavy(), ink.primary())?),
                None,
                None,
            ],
            glyphs: Vec::new(),
            missing: false,
        };
        line.glyphs
            .try_reserve_exact(count)
            .map_err(|_| Error::Budget)?;
        let mut scales = [0.; 3];
        for ch in text.chars() {
            let primary = line.fonts[0].as_ref().ok_or(Bad)?;
            let mut id = primary.glyph_id(ch);
            let mut face = 0;
            if id.0 == 0 {
                let fallback = if matches!(ch as u32, 0x3000..=0x303f | 0x4e00..=0x9fff | 0xff01..=0xff5f)
                {
                    2
                } else {
                    1
                };
                if fallback != ink.primary() && source.0[fallback].is_some() {
                    if line.fonts[fallback].is_none() {
                        line.fonts[fallback] = Some(self.face(source, ink.heavy(), fallback)?);
                    }
                    id = line.fonts[fallback].as_ref().ok_or(Bad)?.glyph_id(ch);
                    if id.0 != 0 {
                        face = fallback;
                    }
                }
                if id.0 == 0 {
                    line.missing = true;
                    id = line.fonts[0].as_ref().ok_or(Bad)?.glyph_id('?');
                }
            }
            let font = line.fonts[face].as_ref().ok_or(Bad)?;
            if scales[face] == 0. {
                scales[face] = scale(ink, font)?;
            }
            let scale = scales[face];
            let style = font.as_scaled(scale);
            if let Some(previous) = line.glyphs.last() {
                // Glyph identifiers belong to their own font. Cross-face
                // kerning could otherwise address an unrelated glyph.
                if previous.face == face {
                    line.width += style.kern(previous.id, id);
                }
                line.width += ink.spacing * ink.size;
            }
            line.glyphs.push(Placed {
                face,
                id,
                scale,
                offset: line.width,
            });
            line.width += style.h_advance(id);
        }
        if !line.width.is_finite() || !(0.0..=65536.).contains(&line.width) {
            return Err(Bad);
        }
        Ok(line)
    }
}

impl Line {
    pub(super) fn has_glyph(&self) -> Result<bool> {
        match self.glyphs.len() {
            0 => Ok(false),
            1 => Ok(!self.missing),
            _ => Err(Error::Framework),
        }
    }

    pub(super) fn draw(
        self,
        ink: &Brush,
        image: &mut CanvasBitmap,
        (x, y): (f32, f32),
        transform: tiny_skia::Transform,
        event: &mut Event,
    ) -> Result<()> {
        if self.glyphs.is_empty() {
            return Ok(());
        }
        if ink.style != D::Fill {
            return Err(Error::Framework);
        }
        let start = match ink.align {
            D::Left => x,
            D::Center => x - self.width / 2.,
            D::Right => x - self.width,
            _ => return Err(Bad),
        };
        if !matrix::drawable(transform) {
            return Ok(());
        }
        // Keep the normal scroll / translation path allocation-free beyond
        // the coverage map. Other transforms rasterize the original outline
        // in final device space, without magnifying a small text bitmap.
        if transform.has_scale() || transform.has_skew() {
            return self.transformed(ink, image, (start, y), transform, event);
        }
        let (start, y) = (start + transform.tx, y + transform.ty);
        let (w, h) = image.dimensions();
        let pixels = image.writable(event)?;
        let [a, r, g, b] = ink.color.to_be_bytes();
        for Placed {
            face,
            id,
            scale,
            offset,
        } in self.glyphs
        {
            let font = self.fonts[face].as_ref().ok_or(Bad)?;
            let letter = id.with_scale_and_position(scale, point(start + offset, y));
            let Some(outline) = font.outline_glyph(letter) else {
                continue;
            };
            let bounds = outline.px_bounds();
            let (left, top) = (bounds.min.x as i32, bounds.min.y as i32);
            let (gw, gh) = (bounds.width() as usize, bounds.height() as usize);
            // Bound ab_glyph's temporary coverage bitmap even if the glyph
            // extends outside the destination or has a very wide advance.
            if gw.max(gh) > 256 {
                return Err(Error::Budget);
            }
            event.charge(gw * gh)?;
            if left >= w as i32 || top >= h as i32 || left + gw as i32 <= 0 || top + gh as i32 <= 0
            {
                continue;
            }
            outline.draw(|u, v, coverage| {
                let (x, y) = (left + u as i32, top + v as i32);
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    return;
                }
                let coverage = if ink.aa {
                    coverage.clamp(0., 1.)
                } else if coverage >= 0.5 {
                    1.
                } else {
                    0.
                };
                let alpha = (f32::from(a) * coverage + 0.5) as u32;
                if alpha == 0 {
                    return;
                }
                let p = &mut pixels[y as usize * w + x as usize];
                let [da, dr, dg, db] = p.to_be_bytes();
                let over = |src: u8, dst: u8| {
                    ((u32::from(src) * alpha + u32::from(dst) * (255 - alpha) + 127) / 255) as u8
                };
                *p = u32::from_be_bytes([over(255, da), over(r, dr), over(g, dg), over(b, db)]);
            });
        }
        Ok(())
    }
}

impl Line {
    fn transformed(
        self,
        ink: &Brush,
        image: &mut CanvasBitmap,
        (start, baseline): (f32, f32),
        transform: tiny_skia::Transform,
        event: &mut Event,
    ) -> Result<()> {
        use ab_glyph::{
            OutlineCurve::{Cubic, Line, Quad},
            Point,
        };
        for Placed {
            face,
            id,
            scale,
            offset,
        } in self.glyphs
        {
            let font = self.fonts[face].as_ref().ok_or(Bad)?;
            let Some(outline) = font.outline(id) else {
                continue;
            };
            if outline.curves.len() > 1024 {
                return Err(Error::Budget);
            }
            event.charge(outline.curves.len() * 8)?;
            let k = scale / font.height_unscaled();
            let map = |p: Point| (start + offset + p.x * k, baseline - p.y * k);
            let mut path = tiny_skia::PathBuilder::new();
            let mut cursor = None;
            for segment in outline.curves {
                let first = match &segment {
                    Line(p, _) | Quad(p, _, _) | Cubic(p, _, _, _) => *p,
                };
                if cursor != Some(first) {
                    if cursor.is_some() {
                        path.close();
                    }
                    let (x, y) = map(first);
                    path.move_to(x, y);
                }
                cursor = Some(match segment {
                    Line(_, p) => {
                        let (x, y) = map(p);
                        path.line_to(x, y);
                        p
                    }
                    Quad(_, control, p) => {
                        let (a, b) = map(control);
                        let (x, y) = map(p);
                        path.quad_to(a, b, x, y);
                        p
                    }
                    Cubic(_, c1, c2, p) => {
                        let (a, b) = map(c1);
                        let (c, d) = map(c2);
                        let (x, y) = map(p);
                        path.cubic_to(a, b, c, d, x, y);
                        p
                    }
                });
            }
            if cursor.is_some() {
                path.close();
                image.shape(path.finish().ok_or(Bad)?, *ink, transform, event)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTS: CanvasFonts = CanvasFonts([
        Some(include_bytes!(
            "../../../../../assets/fonts/Onest-Variable.ttf"
        )),
        Some(include_bytes!(
            "../../../../../assets/fonts/JetBrainsMono-Variable.ttf"
        )),
        Some(include_bytes!(
            "../../../../../assets/fonts/OrbitaHan-Regular.otf"
        )),
    ]);

    #[test]
    fn system_faces_are_lazy_and_measure_the_same_glyphs_as_the_canvas() {
        let mut event = Store::default().mark(&[], &[]).unwrap();
        let mut faces = Faces::default();
        let mut ink = Brush::default();
        let latin = faces.layout(FONTS, &ink, "Люкс", &mut event).unwrap();
        let regular = latin.fonts[0].as_ref().unwrap();
        assert!(faces.0[1..].iter().all(Option::is_none));
        let units = faces.layout(FONTS, &ink, "µT", &mut event).unwrap();
        assert!(Arc::ptr_eq(regular, units.fonts[0].as_ref().unwrap()));
        assert_eq!(units.glyphs[0].face, 1);
        assert!(faces.0[4].is_none());
        let sample = "µ星Ж";
        let line = faces.layout(FONTS, &ink, sample, &mut event).unwrap();
        assert_eq!(
            line.glyphs.iter().map(|g| g.face).collect::<Vec<_>>(),
            [1, 2, 0]
        );
        assert!(faces.0[4].is_some());
        assert!(!line.missing);
        let glyph = |ch: char| {
            let mut bytes = [0; 4];
            let ch = ch.encode_utf8(&mut bytes);
            let mut event = Store::default().mark(&[], &[]).unwrap();
            let mut cache = Faces::default();
            cache.layout(FONTS, &ink, ch, &mut event).unwrap().width
        };
        let widths = sample.chars().map(glyph).sum::<f32>();
        assert!((line.width - widths).abs() < 0.01);
        let mut image = CanvasBitmap::new(80, 30, &mut event).unwrap();
        line.draw(
            &ink,
            &mut image,
            (2., 22.),
            tiny_skia::Transform::identity(),
            &mut event,
        )
        .unwrap();
        for (a, b) in [(2, 10), (13, 26), (30, 43)] {
            let extent = image.pixels();
            let count = extent
                .chunks_exact(80)
                .flat_map(|row| &row[a..b])
                .filter(|pixel| **pixel != 0)
                .count();
            assert!(count > 8, "no glyph in {a}..{b}");
        }
        assert!(faces.metric(FONTS, &ink, Op::Ascent).unwrap() < 0.);
        assert!(faces.metric(FONTS, &ink, Op::Descent).unwrap() > 0.);
        assert!(
            !faces
                .layout(FONTS, &ink, "\u{10ffff}", &mut event)
                .unwrap()
                .has_glyph()
                .unwrap()
        );
        assert!(
            faces
                .layout(FONTS, &ink, "星", &mut event)
                .unwrap()
                .has_glyph()
                .unwrap()
        );
        ink.command(Op::SetFakeBold, &[Value::Int(1)]).unwrap();
        let heavy = faces.layout(FONTS, &ink, "Люкс", &mut event).unwrap();
        assert!(!Arc::ptr_eq(regular, heavy.fonts[0].as_ref().unwrap()));
        ink.command(Op::SetSpacing, &[Value::Int(0.25f32.to_bits() as i32)])
            .unwrap();
        let spaced = faces.layout(FONTS, &ink, "Люкс", &mut event).unwrap();
        assert!((spaced.width - heavy.width - 3. * ink.size * 0.25).abs() < 0.01);
    }
}
