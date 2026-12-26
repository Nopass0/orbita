//! LinearLayout.LayoutParams are event-local. Preserve only a validated
//! weight on the widget, leaving insets and minimum touch sizes to Orbita.
use super::*;

impl Budget {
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
        || !(-2..=0).contains(&height)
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
    pub(super) fn layout_call(&mut self, call: Call, args: &[Value], b: &mut Budget) -> Result<()> {
        use Value::{Int, Layout, Object};
        match (call, args) {
            (Call::LayoutInit, [Layout(i), Int(w), Int(h), rest @ ..]) => {
                let slot = b.layouts.get_mut(usize::from(*i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(weight(*w, *h, rest)?);
            }
            (Call::SetLayout, [Object(view), Layout(i)]) => {
                if !matches!(self.object(*view)?.kind, Node::Text | Node::Button) {
                    return Err(Bad);
                }
                let n = b
                    .layouts
                    .get(usize::from(*i))
                    .copied()
                    .flatten()
                    .ok_or(Bad)?;
                self.objects[*view].weight = n;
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
