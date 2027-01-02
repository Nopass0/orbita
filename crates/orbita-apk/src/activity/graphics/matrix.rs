//! Per-Canvas affine transforms. Save and restore affect the drawing
//! coordinate system, never a second bitmap or the Activity's Paint values.
use super::*;
use tiny_skia::Transform;

const SAVES: usize = 16;

#[derive(Clone)]
pub(super) struct Context {
    pub(super) target: u8,
    pub(super) view: Option<[i32; 2]>,
    pub(super) transform: Transform,
    saved: Vec<Transform>,
}

impl Context {
    pub(super) fn new(target: u8) -> Self {
        Self {
            target,
            view: None,
            transform: Transform::identity(),
            saved: Vec::new(),
        }
    }

    pub(super) fn command(&mut self, op: Op, args: &[Value]) -> Result<Option<Value>> {
        use Op::*;
        let count = self.saved.len() + 1;
        let ts = self.transform;
        let next = match (op, args) {
            (SaveCount, []) => return Ok(Some(Value::Int(count as i32))),
            (Save, []) => {
                if self.saved.len() >= SAVES {
                    return Err(Error::Budget);
                }
                self.saved.try_reserve(1).map_err(|_| Error::Budget)?;
                self.saved.push(ts);
                return Ok(Some(Value::Int(count as i32)));
            }
            (Restore, []) => {
                self.transform = self.saved.pop().ok_or(Bad)?;
                return Ok(None);
            }
            (RestoreToCount, [Value::Int(n)]) => {
                let requested = usize::try_from(*n).map_err(|_| Bad)?;
                if requested == 0 || requested > count {
                    return Err(Bad);
                }
                if requested < count {
                    self.transform = self.saved[requested - 1];
                    self.saved.truncate(requested - 1);
                }
                return Ok(None);
            }
            (Translate, [x, y]) => {
                let (x, y) = point(*x, *y)?;
                ts.pre_translate(x, y)
            }
            (Skew, [x, y]) => {
                let (x, y) = point(*x, *y)?;
                ts.pre_concat(Transform::from_row(1., y, x, 1., 0., 0.))
            }
            (Scale | ScaleAt, [x, y, pivot @ ..]) => {
                let (x, y) = point(*x, *y)?;
                let (px, py) = origin(op == ScaleAt, pivot)?;
                ts.pre_translate(px, py)
                    .pre_scale(x, y)
                    .pre_translate(-px, -py)
            }
            (Rotate | RotateAt, [angle, pivot @ ..]) => {
                let a = number(*angle, -360000., 360000.)? % 360.;
                let (x, y) = origin(op == RotateAt, pivot)?;
                // Preserve exact integer axis flips for quarter turns.
                let rotation = match a {
                    0. => Transform::identity(),
                    90. | -270. => Transform::from_row(0., 1., -1., 0., 0., 0.),
                    180. | -180. => Transform::from_scale(-1., -1.),
                    270. | -90. => Transform::from_row(0., -1., 1., 0., 0., 0.),
                    _ => Transform::from_rotate(a),
                };
                ts.pre_translate(x, y)
                    .pre_concat(rotation)
                    .pre_translate(-x, -y)
            }
            _ => return Err(Bad),
        };
        if !next.is_finite()
            || next.tx.abs().max(next.ty.abs()) > 8192.
            || extent(next) > 16.
            || (drawable(next) && determinant(next).abs() < 1. / 4096.)
        {
            return Err(Error::Budget);
        }
        self.transform = next;
        Ok(None)
    }
}

fn origin(expected: bool, values: &[Value]) -> Result<(f32, f32)> {
    match (expected, values) {
        (true, [x, y]) => point(*x, *y),
        (false, []) => Ok((0., 0.)),
        _ => Err(Bad),
    }
}

fn determinant(ts: Transform) -> f32 {
    ts.sx * ts.sy - ts.kx * ts.ky
}

pub(super) fn drawable(ts: Transform) -> bool {
    determinant(ts) != 0.
}

pub(super) fn extent(ts: Transform) -> f32 {
    (ts.sx.abs() + ts.kx.abs()).max(ts.sy.abs() + ts.ky.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Value::Int;

    fn f(x: f32) -> Value {
        Int(x.to_bits() as i32)
    }

    #[test]
    fn finite_matrix_stack_is_per_canvas_and_invalid_operations_are_atomic() {
        let mut context = Context::new(7);
        assert!(context.command(Op::Restore, &[]).is_err());
        for i in 1..=SAVES {
            assert!(matches!(context.command(Op::Save,&[]), Ok(Some(Int(n))) if n == i as i32));
            context.command(Op::Translate, &[f(2.), f(-1.)]).unwrap();
        }
        assert!(matches!(context.command(Op::Save, &[]), Err(Error::Budget)));
        let old = context.transform;
        for (op, params) in [
            (Op::RestoreToCount, &[Int(0)][..]),
            (Op::RestoreToCount, &[Int(18)]),
            (Op::Scale, &[f(17.), f(1.)]),
            (Op::Rotate, &[f(f32::INFINITY)]),
            (Op::Translate, &[f(f32::NAN), f(1.)]),
        ] {
            assert!(context.command(op, params).is_err());
            assert_eq!(context.transform, old);
        }
        context.command(Op::RestoreToCount, &[Int(3)]).unwrap();
        assert_eq!(context.transform, Transform::from_translate(4., -2.));
        context.command(Op::Restore, &[]).unwrap();
        assert_eq!(context.transform, Transform::from_translate(2., -1.));
        context.command(Op::RestoreToCount, &[Int(1)]).unwrap();
        assert_eq!(context.transform, Transform::identity());
        assert!(matches!(
            context.command(Op::SaveCount, &[]),
            Ok(Some(Int(1)))
        ));
        context
            .command(Op::ScaleAt, &[f(2.), f(2.), f(5.), f(5.)])
            .unwrap();
        let mut pivot = tiny_skia::Point::from_xy(5., 5.);
        context.transform.map_point(&mut pivot);
        assert_eq!(pivot, tiny_skia::Point::from_xy(5., 5.));
        context.command(Op::Skew, &[f(0.5), f(0.)]).unwrap();
        assert_eq!(context.transform.kx, 1.);
    }
}
