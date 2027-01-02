//! LinearLayout.LayoutParams are event-local. Snapshot checked values on
//! attachment, keeping top margins distinct from the widget's own padding.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Params {
    weight: f32,
    height: i32,
    margin: i32,
}

fn logical(value: i32, viewport: Option<Viewport>) -> Result<u16> {
    let dp = match viewport {
        Some(vp) => vp.logical_inset(value)?,
        None => u16::try_from(value).map_err(|_| Bad)?,
    };
    if dp > 2048 {
        return Err(Error::Budget);
    }
    Ok(dp)
}

impl Budget {
    pub(super) fn layout_margin(&mut self, actor: Value, value: Option<Value>) -> Result<Value> {
        let Value::Layout(index) = actor else {
            return Err(Bad);
        };
        let params = self
            .layouts
            .get_mut(usize::from(index))
            .and_then(Option::as_mut)
            .ok_or(Bad)?;
        if let Some(value) = value {
            let px = value.int()?;
            if !(0..=16384).contains(&px) {
                return Err(Error::Budget);
            }
            params.margin = px;
        }
        Ok(Value::Int(params.margin))
    }

    pub(super) fn allocate_layout(&mut self) -> Result<Value> {
        if self.layouts.len() >= NODES {
            return Err(Error::Budget);
        }
        let index = self.layouts.len();
        self.layouts.push(None);
        Ok(Value::Layout(index as u8))
    }
}

fn weight(width: i32, height: i32, args: &[Value]) -> Result<f32> {
    let n = match args {
        [] => 0.,
        [Value::Int(bits)] => f32::from_bits(*bits as u32),
        _ => return Err(Bad),
    };
    if !matches!(width, -2 | -1)
        || !(-2..=16384).contains(&height)
        || !n.is_finite()
        || !(0.0..=1024.).contains(&n)
        || (n != 0. && n < 1. / 65536.)
        || (height == 0 && n == 0.)
    {
        return Err(Bad);
    }
    Ok(n)
}

impl State {
    pub(super) fn layout_call(
        &mut self,
        call: Call,
        args: &[Value],
        b: &mut Budget,
        viewport: Option<Viewport>,
    ) -> Result<()> {
        use Value::{Int, Layout, Object};
        match (call, args) {
            (Call::LayoutInit, [Layout(i), Int(w), Int(h), rest @ ..]) => {
                let slot = b.layouts.get_mut(usize::from(*i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(Params {
                    weight: weight(*w, *h, rest)?,
                    height: *h,
                    margin: 0,
                });
            }
            (Call::SetLayout, [Object(view), Layout(i)]) => {
                let kind = self.object(*view)?.kind;
                let n = b
                    .layouts
                    .get(usize::from(*i))
                    .copied()
                    .flatten()
                    .ok_or(Bad)?;
                let widget = &mut self.objects[*view];
                match kind {
                    Node::Text | Node::Button if n.height <= 0 => {}
                    Node::Image if n.weight == 0. => {
                        widget.image_height = match n.height {
                            -2 => 192,
                            -1 => viewport.map_or(192, Viewport::drawing_height),
                            1.. => logical(n.height, viewport)?.max(1),
                            _ => return Err(Bad),
                        };
                    }
                    // Default full/wrapped dimensions and an optional margin
                    // are valid even when a widget has no weight support.
                    _ if n.weight == 0. && n.height == -2 => {}
                    _ => return Err(Bad),
                }
                widget.margin_top = logical(n.margin, viewport)?;
                widget.weight = n.weight;
                self.view_layout(*view, n.height == -1);
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_columns_reject_nonfinite_or_hidden_controls() {
        let arg = |n: f32| [Value::Int(n.to_bits() as i32)];
        assert_eq!(weight(-1, -1, &arg(0.5)), Ok(0.5));
        assert_eq!(weight(-1, 0, &arg(2.)), Ok(2.));
        assert_eq!(weight(-1, -2, &[]), Ok(0.));
        for n in [-1., f32::NAN, f32::INFINITY, f32::MIN_POSITIVE, 4096.] {
            assert_eq!(weight(-1, -2, &arg(n)), Err(Bad));
        }
        assert_eq!(weight(-1, 0, &[]), Err(Bad));
        assert_eq!(weight(0, -2, &[]), Err(Bad));
        assert_eq!(weight(-1, i32::MAX, &[]), Err(Bad));
    }
}
