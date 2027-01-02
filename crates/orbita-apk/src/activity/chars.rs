//! Bounded Java UTF-16 operations. The caller may mutate a char[] during
//! this event. A String always owns its own validated, immutable snapshot.
use super::*;
use crate::dex::CharOp;

fn unit(n: i32) -> Result<u16> {
    u16::try_from(n).map_err(|_| Bad)
}

fn index(n: i32) -> Result<usize> {
    usize::try_from(n).map_err(|_| Bad)
}

fn digit(n: i32, radix: i32) -> i32 {
    if !(2..=36).contains(&radix) {
        return -1;
    }
    // The non-ASCII decimal blocks of Unicode 15.0 start at these zeroes.
    // Character.digit also accepts ASCII and fullwidth Latin letters.
    const ZERO: &[i32] = &[
        0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6,
        0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60,
        0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
        0x1e950, 0x1fbf0,
    ];
    let d = match n {
        0x30..=0x39 => n - 0x30,
        0x41..=0x5a => n - 0x41 + 10,
        0x61..=0x7a => n - 0x61 + 10,
        0xff21..=0xff3a => n - 0xff21 + 10,
        0xff41..=0xff5a => n - 0xff41 + 10,
        0x660..=0x1fbf9 => {
            let d = n - ZERO[ZERO.partition_point(|&v| v <= n) - 1];
            if d >= 10 {
                return -1;
            }
            d
        }
        _ => return -1,
    };
    if d < radix { d } else { -1 }
}

fn for_digit(d: i32, radix: i32) -> i32 {
    if !(2..=36).contains(&radix) || !(0..radix).contains(&d) {
        return 0;
    }
    if d < 10 { 0x30 + d } else { 0x61 + d - 10 }
}

fn upper(n: i32) -> i32 {
    // Rust's full uppercase mapping can expand into several characters.
    // Java Character.toUpperCase returns the simple, one-code-point form.
    match n {
        0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => return n + 8,
        0x1fb3 | 0x1fc3 | 0x1ff3 => return n + 9,
        _ => {}
    }
    let Some(c) = char::from_u32(n as u32) else {
        return n;
    };
    let mut translated = c.to_uppercase();
    match (translated.next(), translated.next()) {
        (Some(one), None) => one as i32,
        _ => n,
    }
}

fn code_point(text: &str, offset: i32) -> Result<i32> {
    let i = index(offset)?;
    if text.is_ascii() {
        return text.as_bytes().get(i).copied().map(i32::from).ok_or(Bad);
    }
    // Java indexes UTF-16 code units. Reading at a low surrogate returns
    // the surrogate itself, even when the preceding high unit is paired.
    match char::decode_utf16(text.encode_utf16().skip(i))
        .next()
        .ok_or(Bad)?
    {
        Ok(c) => Ok(c as i32),
        Err(e) => Ok(i32::from(e.unpaired_surrogate())),
    }
}

fn find_point(text: &str, point: i32, from: usize) -> i32 {
    if let Ok(unit) = u16::try_from(point) {
        return text
            .encode_utf16()
            .skip(from)
            .position(|u| u == unit)
            .map_or(-1, |at| (at + from) as i32);
    }
    let Some(c) = char::from_u32(point as u32) else {
        return -1;
    };
    find_text(text, c.encode_utf8(&mut [0; 4]), from)
}

fn find_text(text: &str, needle: &str, from: usize) -> i32 {
    if needle.is_empty() {
        return from.min(text.encode_utf16().count()) as i32;
    }
    // A valid UTF-8 needle cannot start at the second unit of a pair.
    // Move to the next complete code point at or after the Java offset.
    let mut offset = 0;
    for (start, c) in text.char_indices() {
        if offset >= from {
            let tail = &text[start..];
            return tail.find(needle).map_or(-1, |pos| {
                (offset + tail[..pos].encode_utf16().count()) as i32
            });
        }
        offset += c.len_utf16();
    }
    -1
}

fn encoded(n: i32, storage: &mut [u16; 2]) -> Result<&[u16]> {
    // Java considers an isolated surrogate a valid BMP code point.
    if let Ok(u) = u16::try_from(n) {
        storage[0] = u;
        return Ok(&storage[..1]);
    }
    Ok(char::from_u32(n as u32).ok_or(Bad)?.encode_utf16(storage))
}

impl Budget {
    pub(super) fn chars(&self, id: u8) -> Result<&[u16]> {
        self.chars
            .get(usize::from(id))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    pub(super) fn new_chars(&mut self, count: Value) -> Result<Value> {
        let n = index(count.int()?)?;
        let id = self.char_slot(n)?;
        let dest = self.chars.get_mut(usize::from(id)).ok_or(Bad)?;
        dest.clear();
        dest.resize(n, 0);
        Ok(Value::Chars(id))
    }

    fn copy_chars(&mut self, units: &[u16]) -> Result<Value> {
        let id = self.char_slot(units.len())?;
        let dest = self.chars.get_mut(usize::from(id)).ok_or(Bad)?;
        dest.clear();
        dest.extend_from_slice(units);
        Ok(Value::Chars(id))
    }

    pub(super) fn get_char(&self, array: Value, at: Value) -> Result<Value> {
        let Value::Chars(id) = array else {
            return Err(Bad);
        };
        Ok(Value::Int(i32::from(
            *self.chars(id)?.get(index(at.int()?)?).ok_or(Bad)?,
        )))
    }

    pub(super) fn put_char(&mut self, array: Value, at: Value, v: Value) -> Result<()> {
        let Value::Chars(id) = array else {
            return Err(Bad);
        };
        let dst = self.chars.get_mut(usize::from(id)).ok_or(Bad)?;
        *dst.get_mut(index(at.int()?)?).ok_or(Bad)? = v.int()? as u16;
        Ok(())
    }
}

impl State {
    pub(super) fn char_call(
        &mut self,
        p: &Program,
        op: CharOp,
        args: &[Value],
        b: &mut Budget,
        frame: &mut Frame,
    ) -> Result<Option<Value>> {
        use CharOp::*;
        use Value::{Chars, Int};
        let v = match (op, args) {
            (Digit, [Int(c), Int(radix)]) => Int(digit(i32::from(unit(*c)?), *radix)),
            (DigitPoint, [Int(c), Int(radix)]) => Int(digit(*c, *radix)),
            (ForDigit, [Int(n), Int(radix)]) => Int(for_digit(*n, *radix)),
            (Upper, [Int(c)]) => Int(upper(i32::from(unit(*c)?))),
            (UpperPoint, [Int(c)]) => Int(upper(*c)),
            // Character.charCount deliberately performs no validity check.
            (Count, [Int(c)]) => Int(if *c >= 0x10000 { 2 } else { 1 }),
            (ToChars, [Int(c)]) => b.copy_chars(encoded(*c, &mut [0; 2])?)?,
            (WriteChars, [Int(c), Chars(id), Int(at)]) => {
                let mut pair = [0; 2];
                let source = encoded(*c, &mut pair)?;
                let start = index(*at)?;
                let end = start.checked_add(source.len()).ok_or(Bad)?;
                b.charge(2 * source.len())?;
                let dest = b.chars.get_mut(usize::from(*id)).ok_or(Bad)?;
                dest.get_mut(start..end).ok_or(Bad)?.copy_from_slice(source);
                Int(source.len() as i32)
            }
            (ToArray, [text]) => {
                let s = text.string_ref(p, self)?;
                b.charge(s.len())?;
                let id = b.char_slot(s.encode_utf16().count())?;
                let dest = b.chars.get_mut(usize::from(id)).ok_or(Bad)?;
                dest.clear();
                dest.extend(s.encode_utf16());
                Chars(id)
            }
            (
                IndexPoint | IndexPointFrom | IndexText | IndexTextFrom,
                [text, needle, tail @ ..],
            ) => {
                let from = match (op, tail) {
                    (IndexPoint | IndexText, []) => 0,
                    (IndexPointFrom | IndexTextFrom, [Int(i)]) => (*i).max(0) as usize,
                    _ => return Err(Bad),
                };
                let s = text.string_ref(p, self)?;
                b.charge(s.len())?;
                if matches!(op, IndexPoint | IndexPointFrom) {
                    Int(find_point(&s, needle.int()?, from))
                } else {
                    let needle = needle.string_ref(p, self)?;
                    b.charge(needle.len())?;
                    Int(find_text(&s, &needle, from))
                }
            }
            (LowerRoot | UpperRoot, [text, Value::RootLocale | Value::UsLocale]) => {
                let s = text.string_ref(p, self)?;
                b.charge(s.len())?;
                let converted = if op == LowerRoot {
                    s.to_lowercase()
                } else {
                    s.to_uppercase()
                };
                if s == converted {
                    return Ok(Some(*text));
                }
                if !preferences::plain(&converted) {
                    return Err(Error::Limit);
                }
                b.charge(converted.len())?;
                self.keep_text(&converted, &mut b.live)?
            }
            (CodePointAt, [text, Int(offset)]) => {
                let s = text.string_ref(p, self)?;
                b.charge(s.len())?;
                Int(code_point(&s, *offset)?)
            }
            (Init | InitRange | ValueOf | ValueRange, _) => {
                let (pending, tail) = match (op, args) {
                    (Init | InitRange, [first @ Value::NewString(_), rest @ ..]) => {
                        (Some(*first), rest)
                    }
                    (ValueOf | ValueRange, args) => (None, args),
                    _ => return Err(Bad),
                };
                let (id, start, len) = match (op, tail) {
                    (Init | ValueOf, [Chars(id)]) => (*id, 0, b.chars(*id)?.len()),
                    (InitRange | ValueRange, [Chars(id), Int(start), Int(length)]) => {
                        (*id, index(*start)?, index(*length)?)
                    }
                    _ => return Err(Bad),
                };
                let end = start.checked_add(len).ok_or(Bad)?;
                if end > b.chars(id)?.len() {
                    return Err(Bad);
                }
                b.charge(2 * len)?;
                let text = String::from_utf16(&b.chars(id)?[start..end]).map_err(|_| Bad)?;
                if !preferences::plain(&text) {
                    return Err(Error::Limit);
                }
                let value = self.keep_text(&text, &mut b.live)?;
                if let Some(pending) = pending {
                    frame.complete_string(pending, value);
                    return Ok(None);
                }
                value
            }
            _ => return Err(Bad),
        };
        Ok(Some(v))
    }
}

#[cfg(test)]
mod tests;
