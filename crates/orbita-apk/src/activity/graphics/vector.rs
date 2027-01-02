//! Command-local shapes and Activity-owned Paint / Path objects.
use super::*;
use tiny_skia::{LineCap, LineJoin, Path, PathBuilder, Rect};

const MAX_VERBS: usize = 256;

#[derive(Clone, Copy)]
pub(super) struct Brush {
    pub(super) color: u32,
    pub(super) style: D,
    pub(super) cap: LineCap,
    pub(super) join: LineJoin,
    pub(super) align: D,
    pub(super) size: f32,
    pub(super) width: f32,
    pub(super) aa: bool,
    font: Option<D>,
    fake_bold: bool,
    pub(super) spacing: f32,
}

impl Default for Brush {
    fn default() -> Self {
        Self::with_aa(true)
    }
}
impl Brush {
    pub(super) fn with_aa(aa: bool) -> Self {
        Self {
            color: 0xff000000,
            style: D::Fill,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            align: D::Left,
            size: 16.,
            width: 0.,
            aa,
            font: None,
            fake_bold: false,
            spacing: 0.,
        }
    }
    pub(super) fn heavy(self) -> bool {
        self.font == Some(D::Bold) || self.fake_bold
    }
    pub(super) fn primary(self) -> usize {
        usize::from(self.font == Some(D::Mono))
    }
    pub(super) fn alpha(self) -> u8 {
        (self.color >> 24) as u8
    }
    pub(super) fn command(&mut self, op: Op, args: &[Value]) -> Result<Option<Value>> {
        use Op::*;
        use Value::{DrawingConstant as Const, Int};
        match (op, args) {
            (GetColor, []) => return Ok(Some(Int(self.color as i32))),
            (GetAlpha, []) => return Ok(Some(Int(i32::from(self.alpha())))),
            (GetWidth, []) => return Ok(Some(Int(self.width.to_bits() as i32))),
            (GetSize, []) => return Ok(Some(Int(self.size.to_bits() as i32))),
            (GetSpacing, []) => return Ok(Some(Int(self.spacing.to_bits() as i32))),
            (SetSpacing, [n]) => self.spacing = number(*n, -0.25, 4.)?,
            (GetFakeBold, []) => return Ok(Some(Int(i32::from(self.fake_bold)))),
            (SetFakeBold, [Int(flag @ (0 | 1))]) => self.fake_bold = *flag != 0,
            (GetAlign, []) => return Ok(Some(Const(self.align))),
            (GetStyle, []) => return Ok(Some(Const(self.style))),
            (GetAntiAlias, []) => return Ok(Some(Int(i32::from(self.aa)))),
            (SetColor, [Int(c)]) => self.color = *c as u32,
            (SetArgb, [Int(a), Int(r), Int(g), Int(b)]) => {
                self.color = color(*a, *r, *g, *b)? as u32
            }
            (SetAlpha, [Int(a @ 0..=255)]) => {
                self.color = self.color & 0x00ff_ffff | (*a as u32) << 24
            }
            (SetWidth, [n]) => self.width = number(*n, 0., 128.)?,
            (SetSize, [n]) => self.size = number(*n, 1., 96.)?,
            (SetStyle, [Const(s @ (D::Fill | D::Stroke | D::Both))]) => self.style = *s,
            (SetAlign, [Const(align @ (D::Left | D::Center | D::Right))]) => self.align = *align,
            (GetJoin, []) => {
                return Ok(Some(Const(match self.join {
                    LineJoin::Bevel => D::Bevel,
                    LineJoin::Round => D::JoinRound,
                    LineJoin::Miter => D::Miter,
                    _ => return Err(Bad),
                })));
            }
            (SetJoin, [Const(k)]) => {
                self.join = match k {
                    D::Bevel => LineJoin::Bevel,
                    D::JoinRound => LineJoin::Round,
                    D::Miter => LineJoin::Miter,
                    _ => return Err(Bad),
                }
            }
            (GetCap, []) => {
                return Ok(Some(Const(match self.cap {
                    LineCap::Butt => D::Butt,
                    LineCap::Round => D::Round,
                    LineCap::Square => D::Square,
                })));
            }
            (SetCap, [Const(k)]) => {
                self.cap = match k {
                    D::Butt => LineCap::Butt,
                    D::Round => LineCap::Round,
                    D::Square => LineCap::Square,
                    _ => return Err(Bad),
                }
            }
            (SetTypeface, [font]) => {
                self.font = match *font {
                    Int(0) => None,
                    Const(face @ (D::Normal | D::Bold | D::Mono)) => Some(face),
                    _ => return Err(Bad),
                };
                return Ok(Some(*font));
            }
            (GetTypeface, []) => return Ok(Some(self.font.map(Const).unwrap_or(Int(0)))),
            (AntiAlias, [Int(flag @ (0 | 1))]) => self.aa = *flag != 0,
            (ResetPaint, []) => *self = Self::default(),
            _ => return Err(Bad),
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
enum Verb {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Close,
}
#[derive(Clone, Default)]
pub(super) struct Outline(Arc<Vec<Verb>>);
impl Outline {
    pub(super) fn command(
        &mut self,
        op: Op,
        args: &[Value],
        event: &mut Event,
    ) -> Result<Option<Value>> {
        let command = match (op, args) {
            (Op::IsEmpty, []) => {
                event.charge(self.0.len())?;
                return Ok(Some(Value::Int(i32::from(
                    !self
                        .0
                        .iter()
                        .any(|v| matches!(v, Verb::Line(..) | Verb::Quad(..))),
                ))));
            }
            (Op::ResetPath, []) => {
                self.0 = Arc::new(Vec::new());
                return Ok(None);
            }
            (Op::MoveTo | Op::LineTo, [x, y]) => {
                let (x, y) = point(*x, *y)?;
                if op == Op::MoveTo {
                    Verb::Move(x, y)
                } else {
                    Verb::Line(x, y)
                }
            }
            (Op::QuadTo, [x1, y1, x2, y2]) => {
                let (x1, y1) = point(*x1, *y1)?;
                let (x2, y2) = point(*x2, *y2)?;
                Verb::Quad(x1, y1, x2, y2)
            }
            (Op::Close, []) => Verb::Close,
            _ => return Err(Bad),
        };
        if self.0.len() >= MAX_VERBS {
            return Err(Error::Budget);
        }
        if Arc::get_mut(&mut self.0).is_none() {
            event.charge(self.0.len())?;
        }
        let verbs = Arc::make_mut(&mut self.0);
        verbs.try_reserve(1).map_err(|_| Error::Budget)?;
        verbs.push(command);
        Ok(None)
    }
    pub(super) fn build(&self, event: &mut Event) -> Result<Option<Path>> {
        event.charge(8 * self.0.len())?;
        let mut path = PathBuilder::new();
        let mut segments = false;
        for &verb in self.0.iter() {
            match verb {
                Verb::Move(x, y) => path.move_to(x, y),
                Verb::Line(x, y) => {
                    path.line_to(x, y);
                    segments = true;
                }
                Verb::Quad(a, b, x, y) => {
                    path.quad_to(a, b, x, y);
                    segments = true;
                }
                Verb::Close => path.close(),
            }
        }
        if !segments {
            return Ok(None);
        }
        path.finish().map(Some).ok_or(Bad)
    }
}

pub(super) fn shape(op: Op, args: &[Value], ink: &mut Brush) -> Result<Option<Path>> {
    let shape = match (op, args) {
        (Op::Point, [x, y]) => {
            let (x, y) = point(*x, *y)?;
            let half = ink.width.max(1.) * 0.5;
            ink.style = D::Fill;
            if ink.cap == LineCap::Round {
                PathBuilder::from_circle(x, y, half)
            } else {
                let rect = Rect::from_xywh(x - half, y - half, 2. * half, 2. * half).ok_or(Bad)?;
                Some(PathBuilder::from_rect(rect))
            }
        }
        (Op::Circle, [x, y, r]) => {
            let (x, y) = point(*x, *y)?;
            let radius = number(*r, -4096., 4096.)?;
            if radius <= 0. {
                return Ok(None);
            }
            PathBuilder::from_circle(x, y, radius)
        }
        (Op::Line, [left, top, right, bottom]) => {
            let (x, y) = point(*left, *top)?;
            let (a, b) = point(*right, *bottom)?;
            if x == a && y == b {
                return Ok(None);
            }
            let mut path = PathBuilder::new();
            path.move_to(x, y);
            path.line_to(a, b);
            ink.style = D::Stroke;
            path.finish()
        }
        _ => return Err(Bad),
    };
    shape.map(Some).ok_or(Bad)
}
