//! Callback-local color annotations for bounded Android CharSequence values.
use super::*;
use crate::dex::SpanOp;

const MAX_TEXTS: usize = 8;
const MAX_COLORS: usize = 16;
const MAX_RANGES: usize = 8;

/// One Android foreground color. Byte offsets are valid UTF-8 boundaries
/// in the associated toast. Later entries take precedence on overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    /// First included byte.
    pub start: usize,
    /// First excluded byte.
    pub end: usize,
    /// Android color, packed as 0xAARRGGBB.
    pub argb: u32,
}

#[derive(Clone, Copy)]
struct Range {
    id: u8,
    from: i32,
    to: i32,
    flags: i32,
    paint: Foreground,
}

#[derive(Clone)]
struct Styled {
    value: Value,
    ranges: Vec<Range>,
}

#[derive(Default)]
pub(super) struct Styles {
    strings: Vec<Option<Styled>>,
    colors: Vec<Option<u32>>,
}

impl Styles {
    pub(super) fn new_string(&mut self) -> Result<Value> {
        let len = self.strings.len();
        if len >= MAX_TEXTS {
            return Err(Error::Budget);
        }
        self.strings.push(None);
        Ok(Value::Styled(len as u8))
    }

    pub(super) fn new_color(&mut self) -> Result<Value> {
        let len = self.colors.len();
        if len >= MAX_COLORS {
            return Err(Error::Budget);
        }
        self.colors.push(None);
        Ok(Value::ColorSpan(len as u8))
    }

    fn string(&self, index: u8) -> Result<&Styled> {
        self.strings
            .get(usize::from(index))
            .and_then(Option::as_ref)
            .ok_or(Bad)
    }

    fn ranges(&mut self, index: u8) -> Result<&mut Vec<Range>> {
        self.strings
            .get_mut(usize::from(index))
            .and_then(Option::as_mut)
            .map(|s| &mut s.ranges)
            .ok_or(Bad)
    }

    fn color(&self, index: u8) -> Result<u32> {
        self.colors
            .get(usize::from(index))
            .copied()
            .flatten()
            .ok_or(Bad)
    }

    pub(super) fn plain(&self, index: u8) -> Result<Value> {
        Ok(self.string(index)?.value)
    }

    pub(super) fn snapshot(&self, index: u8) -> Result<Vec<Foreground>> {
        Ok(self.string(index)?.ranges.iter().map(|r| r.paint).collect())
    }
}

// Android counts UTF-16 code units, the renderer uses UTF-8 byte offsets.
// A range splitting a surrogate pair has no independent glyph.
fn boundary(text: &str, units: i32) -> Result<usize> {
    let mut remaining = usize::try_from(units).map_err(|_| Bad)?;
    for (at, ch) in text.char_indices() {
        if remaining == 0 {
            return Ok(at);
        }
        remaining = remaining.checked_sub(ch.len_utf16()).ok_or(Bad)?;
    }
    (remaining == 0).then_some(text.len()).ok_or(Bad)
}

impl State {
    pub(super) fn span_call(
        &self,
        p: &Program,
        op: SpanOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use SpanOp::*;
        use Value::{ColorSpan, Int, Styled as Sequence};
        match (op, args) {
            (Text, [Sequence(index), source]) => {
                let styled = if let Sequence(other) = source {
                    b.styles.string(*other)?.clone()
                } else {
                    Styled {
                        value: source.snapshot(self)?,
                        ranges: Vec::new(),
                    }
                };
                let text = styled.value.string_ref(p, self)?;
                b.charge(text.len())?;
                let slot = b.styles.strings.get_mut(usize::from(*index)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(styled);
            }
            (Color, [ColorSpan(id), Int(argb)]) => {
                let slot = b.styles.colors.get_mut(usize::from(*id)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(*argb as u32);
            }
            (Foreground, [ColorSpan(id)]) => return Ok(Some(Int(b.styles.color(*id)? as i32))),
            (
                Set,
                [
                    Sequence(index),
                    ColorSpan(id),
                    Int(from),
                    Int(to),
                    Int(flags),
                ],
            ) => {
                if from > to || !matches!(flags, 0x11 | 0x12 | 0x21 | 0x22) {
                    return Err(Bad);
                }
                let value = b.styles.plain(*index)?.string_ref(p, self)?;
                b.charge(value.len())?;
                let start = boundary(&value, *from)?;
                let end = boundary(&value, *to)?;
                let argb = b.styles.color(*id)?;
                if start == end && *flags == 0x21 {
                    return Ok(None);
                }
                let ranges = b.styles.ranges(*index)?;
                ranges.retain(|span| span.id != *id);
                if ranges.len() >= MAX_RANGES {
                    return Err(Error::Budget);
                }
                ranges.push(Range {
                    id: *id,
                    from: *from,
                    to: *to,
                    flags: *flags,
                    paint: self::Foreground { start, end, argb },
                });
            }
            (Remove, [Sequence(index), ColorSpan(id)]) => {
                b.styles.color(*id)?;
                b.styles.ranges(*index)?.retain(|r| r.id != *id);
            }
            (Start | End | Flags, [Sequence(index), ColorSpan(id)]) => {
                b.styles.color(*id)?;
                let range = b.styles.string(*index)?.ranges.iter().find(|r| r.id == *id);
                return Ok(Some(Int(match (op, range) {
                    (Start, Some(r)) => r.from,
                    (End, Some(r)) => r.to,
                    (Flags, Some(r)) => r.flags,
                    (Flags, None) => 0,
                    _ => -1,
                })));
            }
            _ => return Err(Bad),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
