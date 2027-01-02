//! Mutable RectF geometry. No display surface, pixel buffer or native handle
//! is ever available through a rectangle. Edges may be inverted or empty.
use super::*;
use tiny_skia::{Path, PathBuilder, Rect};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    pub(super) fn new(coords: &[Value]) -> Result<Self> {
        let [left, top, right, bottom] = coords else {
            return Err(Bad);
        };
        let (left, top) = point(*left, *top)?;
        let (right, bottom) = point(*right, *bottom)?;
        Ok(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    pub(super) fn edge(&mut self, edge: GraphicMember) -> Result<&mut f32> {
        Ok(match edge {
            GraphicMember::Left => &mut self.left,
            GraphicMember::Top => &mut self.top,
            GraphicMember::Right => &mut self.right,
            GraphicMember::Bottom => &mut self.bottom,
            _ => return Err(Bad),
        })
    }

    fn empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub(super) fn command(&mut self, op: Op, args: &[Value]) -> Result<Option<Value>> {
        use Op::*;
        let float = |n: f32| Value::Int(n.to_bits() as i32);
        let answer = match (op, args) {
            (SetEmpty, []) => {
                *self = Self::default();
                return Ok(None);
            }
            (SetBounds, coords) => {
                *self = Self::new(coords)?;
                return Ok(None);
            }
            (Inset | Offset, [dx, dy]) => {
                let (x, y) = point(*dx, *dy)?;
                let sign = if op == Inset { -1. } else { 1. };
                *self = Self::new(&[
                    float(self.left + x),
                    float(self.top + y),
                    float(self.right + sign * x),
                    float(self.bottom + sign * y),
                ])?;
                return Ok(None);
            }
            (RectEmpty, []) => Value::Int(i32::from(self.empty())),
            (RectWidth, []) => float(self.right - self.left),
            (RectHeight, []) => float(self.bottom - self.top),
            (CenterX, []) => float((self.left + self.right) * 0.5),
            (CenterY, []) => float((self.top + self.bottom) * 0.5),
            (Contains, [x, y]) => {
                let (x, y) = point(*x, *y)?;
                Value::Int(i32::from(
                    self.left <= x && x < self.right && self.top <= y && y < self.bottom,
                ))
            }
            _ => return Err(Bad),
        };
        Ok(Some(answer))
    }

    pub(super) fn shape(self, op: Op, args: &[Value]) -> Result<Option<Path>> {
        use Op::*;
        let rect =
            || tiny_skia::Rect::from_ltrb(self.left, self.top, self.right, self.bottom).ok_or(Bad);
        match (op, args) {
            (Rect | DrawRectF | Oval | DrawOvalF, []) => {
                if self.empty() {
                    return Ok(None);
                }
                if matches!(op, Rect | DrawRectF) {
                    Ok(Some(PathBuilder::from_rect(rect()?)))
                } else {
                    PathBuilder::from_oval(rect()?).map(Some).ok_or(Bad)
                }
            }
            (RoundRect | DrawRoundF, [rx, ry]) => {
                let (rx, ry) = point(*rx, *ry)?;
                if self.empty() {
                    return Ok(None);
                }
                rounded(rect()?, rx, ry).map(Some)
            }
            (DrawArcF, [start, sweep, Value::Int(center @ (0 | 1))]) => {
                let start = number(*start, -360000., 360000.)?;
                let sweep = number(*sweep, -360000., 360000.)?;
                if self.empty() || sweep == 0. {
                    return Ok(None);
                }
                arc(rect()?, start, sweep, *center != 0).map(Some)
            }
            _ => Err(Bad),
        }
    }
}

fn rounded(rect: Rect, rx: f32, ry: f32) -> Result<Path> {
    if rx <= 0. || ry <= 0. {
        return Ok(PathBuilder::from_rect(rect));
    }
    let (x0, x1, y0, y1) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    // One scale factor preserves the aspect ratio of oversized corners.
    let scale = 1.0_f32
        .min(rect.width() / (rx * 2.))
        .min(rect.height() / (ry * 2.));
    let (x, y) = (rx * scale, ry * scale);
    // Cubic quarter-ellipse control points at 4/3 * tan(pi / 8).
    let (u, v) = (x * 0.552_284_8, y * 0.552_284_8);
    let mut path = PathBuilder::new();
    path.move_to(x0 + x, y0);
    path.line_to(x1 - x, y0);
    path.cubic_to(x1 - x + u, y0, x1, y0 + y - v, x1, y0 + y);
    path.line_to(x1, y1 - y);
    path.cubic_to(x1, y1 - y + v, x1 - x + u, y1, x1 - x, y1);
    path.line_to(x0 + x, y1);
    path.cubic_to(x0 + x - u, y1, x0, y1 - y + v, x0, y1 - y);
    path.line_to(x0, y0 + y);
    path.cubic_to(x0, y0 + y - v, x0 + x - u, y0, x0 + x, y0);
    path.close();
    path.finish().ok_or(Bad)
}

fn arc(rect: Rect, start: f32, sweep: f32, center: bool) -> Result<Path> {
    if sweep.abs() >= 360. {
        return PathBuilder::from_oval(rect).ok_or(Bad);
    }
    // Android angles are degrees, clockwise from 3 o'clock. At most four
    // quarter arcs are emitted, even if the caller specified a huge angle.
    let parts = (libm::ceilf(sweep.abs() / 90.) as usize).clamp(1, 4);
    let step = sweep.to_radians() / parts as f32;
    let angle = (start % 360.).to_radians();
    let k = 4. / 3. * libm::tanf(step * 0.25);
    let (rx, ry) = (rect.width() * 0.5, rect.height() * 0.5);
    let (cx, cy) = (rect.left() + rx, rect.top() + ry);
    let sample = |t: f32| {
        let (s, c) = libm::sincosf(t);
        (cx + rx * c, cy + ry * s, -rx * s * k, ry * c * k)
    };
    let mut from = sample(angle);
    let mut path = PathBuilder::new();
    if center {
        path.move_to(cx, cy);
        path.line_to(from.0, from.1);
    } else {
        path.move_to(from.0, from.1);
    }
    for part in 1..=parts {
        let to = sample(angle + step * part as f32);
        path.cubic_to(
            from.0 + from.2,
            from.1 + from.3,
            to.0 - to.2,
            to.1 - to.3,
            to.0,
            to.1,
        );
        from = to;
    }
    if center {
        path.close();
    }
    path.finish().ok_or(Bad)
}
