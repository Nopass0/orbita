//! Isolated APK graphics. The Activity owns all bitmap/paint/path/canvas
//! handles. A failed DEX transaction discards its copy-on-write pixels.
use super::*;
use crate::dex::{DrawingConstant as D, DrawingOp as Op, Graphic as Kind, GraphicMember};
mod bounds;
mod matrix;
mod surface;
#[cfg(test)]
mod tests;
mod text;
mod vector;

use bounds::Bounds;
pub use surface::CanvasBitmap;

#[derive(Clone, Copy)]
pub(crate) struct CanvasFonts([Option<&'static [u8]>; 3]);
use vector::{Brush, Outline};

const SLOTS: usize = 32;
const BITMAPS: usize = 4;
const WORK: usize = 2 * 1024 * 1024;
const COMMANDS: usize = 512;
const GLYPHS: usize = 256;

#[derive(Clone)]
enum Item {
    Reserved(Kind),
    Image(CanvasBitmap),
    Canvas(matrix::Context),
    Paint(Brush),
    Path(Outline),
    RectF(Bounds),
    Metrics([f32; 3]),
}
impl Item {
    fn kind(&self) -> Option<Kind> {
        Some(match self {
            Self::Reserved(_) => return None,
            Self::Image(_) => Kind::Bitmap,
            Self::Canvas(_) => Kind::Canvas,
            Self::Paint(_) => Kind::Paint,
            Self::Path(_) => Kind::Path,
            Self::RectF(_) => Kind::RectF,
            Self::Metrics(_) => Kind::FontMetrics,
        })
    }
}

#[derive(Default, Clone)]
pub(super) struct Store(Vec<Option<Item>>, text::Faces);

pub(super) struct Event {
    live: u32,
    alloc: bool,
    bitmaps: usize,
    work: usize,
    commands: usize,
    glyphs: usize,
}

impl Event {
    fn charge(&mut self, n: usize) -> Result<()> {
        self.work = self.work.checked_sub(n).ok_or(Error::Budget)?;
        Ok(())
    }
    fn verbs(&mut self, n: usize) -> Result<()> {
        self.commands = self.commands.checked_sub(n).ok_or(Error::Budget)?;
        Ok(())
    }
    fn alive(&self, slot: u8) -> bool {
        slot < SLOTS as u8 && self.live & (1 << slot) != 0
    }
}

impl Store {
    fn item(&self, slot: u8) -> Result<&Item> {
        self.0
            .get(usize::from(slot))
            .and_then(Option::as_ref)
            .ok_or(Bad)
    }

    fn inner(&mut self, slot: u8) -> Result<&mut Item> {
        self.0
            .get_mut(usize::from(slot))
            .and_then(Option::as_mut)
            .ok_or(Bad)
    }

    pub(super) fn ready(&self, kind: Kind, slot: u8) -> Result<()> {
        (self.item(slot)?.kind() == Some(kind))
            .then_some(())
            .ok_or(Bad)
    }

    fn root(&self, kind: Kind, slot: u8, event: &mut Event) -> Result<()> {
        self.ready(kind, slot)?;
        if !event.alive(slot) {
            event.live |= 1 << slot;
            match self.item(slot)? {
                Item::Canvas(canvas) => self.root(Kind::Bitmap, canvas.target, event)?,
                Item::Image(_) => event.bitmaps += 1,
                _ => {}
            }
        }
        Ok(())
    }

    // Only typed Activity fields and bound ImageViews survive an event.
    // A Canvas retains its target even if the field for the bitmap was cleared.
    pub(super) fn mark(&self, fields: &[Value], views: &[Object]) -> Result<Event> {
        let mut event = Event {
            live: 0,
            alloc: false,
            bitmaps: 0,
            work: WORK,
            commands: COMMANDS,
            glyphs: GLYPHS,
        };
        if self.0.is_empty() {
            return Ok(event);
        }
        for &value in fields {
            if let Value::Graphic(kind, slot) = value {
                self.root(kind, slot, &mut event)?;
            }
        }
        for view in views {
            if let Some(slot) = view.drawing {
                if view.kind != Node::Image {
                    return Err(Bad);
                }
                self.root(Kind::Bitmap, slot, &mut event)?;
            }
        }
        Ok(event)
    }

    fn insert(&mut self, kind: Kind, item: Item, event: &mut Event) -> Result<Value> {
        if !event.alloc {
            for (i, cell) in self.0.iter_mut().enumerate() {
                if !event.alive(i as u8) {
                    *cell = None;
                }
            }
            event.alloc = true;
        }
        let slot = event.live.trailing_ones() as usize;
        if slot >= SLOTS {
            return Err(Error::Budget);
        }
        if slot == self.0.len() {
            self.0.try_reserve(1).map_err(|_| Error::Budget)?;
            self.0.push(Some(item));
        } else {
            *self.0.get_mut(slot).ok_or(Bad)? = Some(item);
        }
        event.live |= 1 << slot;
        Ok(Value::Graphic(kind, slot as u8))
    }

    /// Allocate a bounded offscreen frame without exporting its Bitmap to the
    /// APK. Repaint replaces the old pixels rather than detaching and copying
    /// a surface that would be cleared immediately.
    pub(super) fn view_canvas(
        &mut self,
        size: [i32; 2],
        background: u32,
        previous: Option<u8>,
        event: &mut Event,
    ) -> Result<(u8, Value)> {
        if size.iter().any(|v| !(1..=16384).contains(v)) {
            return Err(Error::Budget);
        }
        let [w, h] = size.map(|n| n as f32);
        let scale = (CanvasBitmap::MAX_EDGE as f32 / w.max(h))
            .min(libm::sqrtf(CanvasBitmap::MAX_PIXELS as f32 / (w * h)))
            .min(1.);
        let [x, y] = [w, h].map(|n| ((n * scale) as i32).max(1));
        let mut surface = CanvasBitmap::new(x, y, event)?;
        if background != 0 {
            surface.erase(background, event)?;
        }
        let slot = if let Some(slot) = previous {
            if !event.alive(slot) {
                return Err(Bad);
            }
            *self.destination(slot)? = surface;
            slot
        } else {
            if event.bitmaps >= BITMAPS {
                return Err(Error::Budget);
            }
            let Value::Graphic(Kind::Bitmap, slot) =
                self.insert(Kind::Bitmap, Item::Image(surface), event)? else {
                    return Err(Bad);
                };
            event.bitmaps += 1;
            slot
        };
        let mut context = matrix::Context::new(slot);
        context.view = Some(size);
        context.transform = tiny_skia::Transform::from_scale(x as f32 / w, y as f32 / h);
        let canvas = self.insert(Kind::Canvas, Item::Canvas(context), event)?;
        Ok((slot, canvas))
    }

    pub(super) fn reserve(&mut self, kind: Kind, event: &mut Event) -> Result<Value> {
        if kind == Kind::Bitmap {
            return Err(Bad);
        }
        self.insert(kind, Item::Reserved(kind), event)
    }

    fn init(&mut self, slot: u8, item: Item) -> Result<()> {
        if !matches!(self.item(slot)?,Item::Reserved(k) if item.kind() == Some(*k)) {
            return Err(Bad);
        }
        *self.inner(slot)? = item;
        Ok(())
    }

    pub(super) fn bitmap(&self, slot: u8) -> Result<&CanvasBitmap> {
        let Item::Image(image) = self.item(slot)? else {
            return Err(Bad);
        };
        Ok(image)
    }
    fn destination(&mut self, slot: u8) -> Result<&mut CanvasBitmap> {
        let Item::Image(image) = self.inner(slot)? else {
            return Err(Bad);
        };
        Ok(image)
    }
    pub(super) fn member(
        &mut self,
        actor: Value,
        member: GraphicMember,
        value: Option<Value>,
        event: &mut Event,
    ) -> Result<Value> {
        event.verbs(1)?;
        let Value::Graphic(kind, slot) = actor else {
            return Err(Bad);
        };
        if !event.alive(slot) {
            return Err(Bad);
        }
        self.ready(kind, slot)?;
        let current = match (self.inner(slot)?, member) {
            (Item::RectF(bounds), edge) => bounds.edge(edge)?,
            (Item::Metrics(m), GraphicMember::Ascent) => &mut m[0],
            (Item::Metrics(m), GraphicMember::Descent) => &mut m[1],
            (Item::Metrics(m), GraphicMember::Leading) => &mut m[2],
            _ => return Err(Bad),
        };
        if let Some(new) = value {
            *current = number(new, -4096., 4096.)?;
        }
        Ok(Value::Int(current.to_bits() as i32))
    }

    fn bounds(&self, slot: u8) -> Result<Bounds> {
        let Item::RectF(rect) = self.item(slot)? else {
            return Err(Bad);
        };
        Ok(*rect)
    }
    fn paint(&self, slot: u8) -> Result<Brush> {
        let Item::Paint(ink) = self.item(slot)? else {
            return Err(Bad);
        };
        Ok(*ink)
    }
    fn path(&self, slot: u8) -> Result<Outline> {
        let Item::Path(path) = self.item(slot)? else {
            return Err(Bad);
        };
        Ok(path.clone())
    }

    fn call(
        &mut self,
        op: Op,
        args: &[Value],
        event: &mut Event,
        text: Option<&str>,
        font: Option<CanvasFonts>,
    ) -> Result<Option<Value>> {
        use Kind::*;
        use Op::*;
        use Value::{DrawingConstant as Constant, Graphic as Ref, Int};
        event.verbs(1)?;
        for arg in args {
            if let Ref(_, slot) = *arg
                && !event.alive(slot)
            {
                return Err(Bad);
            }
        }
        let answer = match (op, args) {
            (Create, [Int(w), Int(h), Constant(D::Argb8888)]) => {
                if event.bitmaps >= BITMAPS {
                    return Err(Error::Budget);
                }
                let image = CanvasBitmap::new(*w, *h, event)?;
                event.bitmaps += 1;
                self.insert(Bitmap, Item::Image(image), event)?
            }
            (Argb, [Int(a), Int(r), Int(g), Int(b)]) => Int(color(*a, *r, *g, *b)?),
            (Rgb, [Int(r), Int(g), Int(b)]) => Int(color(255, *r, *g, *b)?),
            (Channel(shift @ (0 | 8 | 16 | 24)), [Int(argb)]) => Int((argb >> shift) & 255),
            (Erase, [Ref(Bitmap, id), Int(argb)]) => {
                self.destination(*id)?.erase(*argb as u32, event)?;
                return Ok(None);
            }
            (SetPixel, [Ref(Bitmap, id), Int(x), Int(y), Int(argb)]) => {
                self.destination(*id)?.set(*x, *y, *argb as u32, event)?;
                return Ok(None);
            }
            (Mutable | Config, [Ref(Bitmap, id)]) => {
                self.ready(Bitmap, *id)?;
                if op == Mutable {
                    Int(1)
                } else {
                    Constant(D::Argb8888)
                }
            }
            (CanvasInit, [Ref(Canvas, id), Ref(Bitmap, target)]) => {
                self.ready(Bitmap, *target)?;
                self.init(*id, Item::Canvas(matrix::Context::new(*target)))?;
                return Ok(None);
            }
            (PaintInit | PaintFlags | CopyPaint, [Ref(Paint, id), rest @ ..]) => {
                let ink = match (op, rest) {
                    (PaintInit, []) => Brush::default(),
                    (PaintFlags, [Int(flags)]) if (0..=1).contains(flags) => {
                        Brush::with_aa(*flags != 0)
                    }
                    (CopyPaint, [Ref(Paint, other)]) => self.paint(*other)?,
                    _ => return Err(Bad),
                };
                self.init(*id, Item::Paint(ink))?;
                return Ok(None);
            }
            (PathInit | CopyPath, [Ref(Path, id), rest @ ..]) => {
                let value = match (op, rest) {
                    (PathInit, []) => Outline::default(),
                    (CopyPath, [Ref(Path, other)]) => self.path(*other)?,
                    _ => return Err(Bad),
                };
                self.init(*id, Item::Path(value))?;
                return Ok(None);
            }
            (RectInit | RectCoords | CopyRect, [Ref(RectF, id), rest @ ..]) => {
                let rect = match (op, rest) {
                    (RectInit, []) => Bounds::default(),
                    (RectCoords, coords) => Bounds::new(coords)?,
                    (CopyRect, [Ref(RectF, other)]) => self.bounds(*other)?,
                    _ => return Err(Bad),
                };
                self.init(*id, Item::RectF(rect))?;
                return Ok(None);
            }
            (SetRect, [Ref(RectF, id), Ref(RectF, other)]) => {
                let copy = self.bounds(*other)?;
                let Item::RectF(rect) = self.inner(*id)? else {
                    return Err(Bad);
                };
                *rect = copy;
                return Ok(None);
            }
            (_, [Ref(RectF, id), rest @ ..]) => {
                let Item::RectF(rect) = self.inner(*id)? else {
                    return Err(Bad);
                };
                return rect.command(op, rest);
            }
            (Measure | HasGlyph, [Ref(Paint, id), _])
            | (MeasureRange, [Ref(Paint, id), _, Int(_), Int(_)]) => {
                let ink = self.paint(*id)?;
                let line =
                    self.1
                        .layout(font.ok_or(Error::Framework)?, &ink, text.ok_or(Bad)?, event)?;
                if op == HasGlyph {
                    Int(i32::from(line.has_glyph()?))
                } else {
                    Int(line.width.to_bits() as i32)
                }
            }
            (MetricsInit, [Ref(FontMetrics, id)]) => {
                self.init(*id, Item::Metrics([0.; 3]))?;
                return Ok(None);
            }
            (GetMetrics, [Ref(Paint, id)]) => {
                let ink = self.paint(*id)?;
                let metrics = self.1.metrics(font.ok_or(Error::Framework)?, &ink)?;
                self.insert(FontMetrics, Item::Metrics(metrics), event)?
            }
            (FillMetrics, [Ref(Paint, id), destination]) => {
                let ink = self.paint(*id)?;
                let metrics = self.1.metrics(font.ok_or(Error::Framework)?, &ink)?;
                match destination {
                    Ref(FontMetrics, k) => {
                        let Item::Metrics(data) = self.inner(*k)? else {
                            return Err(Bad);
                        };
                        *data = metrics;
                    }
                    Int(0) => {}
                    _ => return Err(Bad),
                }
                Int((metrics[1] - metrics[0] + metrics[2]).to_bits() as i32)
            }
            (Ascent | Descent, [Ref(Paint, id)]) => {
                let ink = self.paint(*id)?;
                Int(self
                    .1
                    .metric(font.ok_or(Error::Framework)?, &ink, op)?
                    .to_bits() as i32)
            }
            (SetPaint, [Ref(Paint, id), Ref(Paint, other)]) => {
                let copy = self.paint(*other)?;
                let Item::Paint(ink) = self.inner(*id)? else {
                    return Err(Bad);
                };
                *ink = copy;
                return Ok(None);
            }
            (_, [Ref(Paint, id), rest @ ..]) => {
                let Item::Paint(ink) = self.inner(*id)? else {
                    return Err(Bad);
                };
                return ink.command(op, rest);
            }
            (_, [Ref(Path, id), rest @ ..]) => {
                let Item::Path(path) = self.inner(*id)? else {
                    return Err(Bad);
                };
                return path.command(op, rest, event);
            }
            (_, [Ref(Canvas, id), rest @ ..]) => {
                let Item::Canvas(canvas) = self.inner(*id)? else {
                    return Err(Bad);
                };
                if matches!(
                    op,
                    Save | SaveCount
                        | Restore
                        | RestoreToCount
                        | Translate
                        | Rotate
                        | RotateAt
                        | Scale
                        | ScaleAt
                        | Skew
                ) {
                    return canvas.command(op, rest);
                }
                if let Some(size) = canvas.view
                    && matches!(op, Width | Height) && rest.is_empty() {
                    return Ok(Some(Int(size[usize::from(op == Height)])));
                }
                let (target, ts) = (canvas.target, canvas.transform);
                match (op, rest) {
                    (Width, []) => Int(self.bitmap(target)?.width as i32),
                    (Height, []) => Int(self.bitmap(target)?.height as i32),
                    (DrawPaint, [Ref(Paint, id)]) => {
                        let ink = self.paint(*id)?;
                        self.destination(target)?.over(ink.color, event)?;
                        return Ok(None);
                    }
                    (DrawColor, [Int(color)]) => {
                        self.destination(target)?.over(*color as u32, event)?;
                        return Ok(None);
                    }
                    (DrawBitmap, [Ref(Bitmap, source), left, top, style]) => {
                        let source = self.bitmap(*source)?.clone();
                        let alpha = match style {
                            Ref(Paint, id) => self.paint(*id)?.alpha(),
                            Int(0) => 255,
                            _ => return Err(Bad),
                        };
                        self.destination(target)?.blit(
                            &source,
                            point(*left, *top)?,
                            alpha,
                            ts,
                            event,
                        )?;
                        return Ok(None);
                    }
                    (Text, [_, x, y, Ref(Paint, id)])
                    | (TextRange, [_, Int(_), Int(_), x, y, Ref(Paint, id)]) => {
                        let ink = self.paint(*id)?;
                        let line = self.1.layout(
                            font.ok_or(Error::Framework)?,
                            &ink,
                            text.ok_or(Bad)?,
                            event,
                        )?;
                        line.draw(&ink, self.destination(target)?, point(*x, *y)?, ts, event)?;
                        return Ok(None);
                    }
                    (DrawPath, [Ref(Path, path), Ref(Paint, id)]) => {
                        let ink = self.paint(*id)?;
                        let path = self.path(*path)?;
                        if let Some(shape) = path.build(event)? {
                            self.destination(target)?.shape(shape, ink, ts, event)?;
                        }
                        return Ok(None);
                    }
                    (
                        Rect | RoundRect | Oval | DrawRectF | DrawRoundF | DrawOvalF | DrawArcF,
                        [args @ .., Ref(Paint, id)],
                    ) => {
                        let ink = self.paint(*id)?;
                        let (bounds, params) = match (op, args) {
                            (Rect | RoundRect | Oval, [x, y, a, b, tail @ ..]) => {
                                (Bounds::new(&[*x, *y, *a, *b])?, tail)
                            }
                            (
                                DrawRectF | DrawRoundF | DrawOvalF | DrawArcF,
                                [Ref(RectF, rect), tail @ ..],
                            ) => (self.bounds(*rect)?, tail),
                            _ => return Err(Bad),
                        };
                        if let Some(shape) = bounds.shape(op, params)? {
                            self.destination(target)?.shape(shape, ink, ts, event)?;
                        }
                        return Ok(None);
                    }
                    (Point | Circle | Line, [coords @ .., Ref(Paint, id)]) => {
                        let mut ink = self.paint(*id)?;
                        if let Some(shape) = vector::shape(op, coords, &mut ink)? {
                            self.destination(target)?.shape(shape, ink, ts, event)?;
                        }
                        return Ok(None);
                    }
                    _ => return Err(Bad),
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(answer))
    }
}

fn number(arg: Value, min: f32, max: f32) -> Result<f32> {
    let v = f32::from_bits(arg.int()? as u32);
    (min..=max).contains(&v).then_some(v).ok_or(Bad)
}

fn point(x: Value, y: Value) -> Result<(f32, f32)> {
    Ok((number(x, -4096., 4096.)?, number(y, -4096., 4096.)?))
}

fn color(a: i32, r: i32, g: i32, b: i32) -> Result<i32> {
    let byte = |x| u8::try_from(x).map_err(|_| Bad);
    Ok(i32::from_be_bytes([byte(a)?, byte(r)?, byte(g)?, byte(b)?]))
}

fn face(value: Value) -> Result<bool> {
    match value {
        Value::DrawingConstant(D::Bold) => Ok(true),
        Value::DrawingConstant(D::Normal) | Value::Int(0) => Ok(false),
        _ => Err(Bad),
    }
}

impl State {
    pub(super) fn drawing_call(
        &mut self,
        p: &Program,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        if op == Op::LabelFace {
            let [Value::Object(id), font] = args else {
                return Err(Bad);
            };
            let view = self.objects.get_mut(*id).filter(|o| o.ready).ok_or(Bad)?;
            if !matches!(view.kind, Node::Text | Node::Button) {
                return Err(Bad);
            }
            view.bold = Some(face(*font)?);
            return Ok(None);
        }
        let line = if matches!(
            op,
            Op::Text | Op::Measure | Op::TextRange | Op::MeasureRange | Op::HasGlyph
        ) {
            let s = args
                .get(1)
                .ok_or(Bad)?
                .snapshot(self)?
                .string_ref(p, self)?;
            if s.len() > 1024 {
                return Err(Error::Budget);
            }
            if matches!(op, Op::TextRange | Op::MeasureRange) {
                let [Value::Int(start), Value::Int(end)] = args.get(2..4).ok_or(Bad)? else {
                    return Err(Bad);
                };
                Some(super::strings::substring(&s, *start, Some(*end))?)
            } else {
                Some(s.into_owned())
            }
        } else {
            None
        };
        self.graphics
            .call(op, args, &mut b.graphics, line.as_deref(), p.drawing_font)
    }
}

impl crate::Package {
    /// A static, trusted system font for Canvas text. No APK resource or file
    /// can supply a font or obtain this reference.
    pub fn set_drawing_font(&mut self, font: &'static [u8]) {
        if let Ok(program) = &mut self.program {
            program.drawing_font = Some(CanvasFonts([Some(font), None, None]));
        }
    }

    /// Register the UI's primary, alternative and Han typefaces. Only a
    /// missing glyph requests a fallback, with no eager font parsing.
    pub fn set_drawing_fonts(
        &mut self,
        primary: &'static [u8],
        mono: &'static [u8],
        han: &'static [u8],
    ) {
        if let Ok(program) = &mut self.program {
            program.drawing_font = Some(CanvasFonts([Some(primary), Some(mono), Some(han)]));
        }
    }
}

impl Activity {
    /// A snapshot is shared with the native compositor. Further writes by
    /// this Activity detach the pixels before they can affect a prior frame.
    pub fn drawing_image(&self, object: usize) -> Option<&CanvasBitmap> {
        if self.closed {
            return None;
        }
        let view = self.state.object(object).ok()?;
        if view.kind != Node::Image {
            return None;
        }
        self.state.graphics.bitmap(view.drawing?).ok()
    }
}
