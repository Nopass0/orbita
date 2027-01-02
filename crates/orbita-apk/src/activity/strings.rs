//! Small Java text operations shared by callbacks and Activity creation.
//! StringBuilder identities belong to one event. Only immutable, bounded
//! snapshots can survive it as fields, widget text, preferences or extras.
use super::*;
use crate::dex::StringOp;
use alloc::borrow::Cow;

const BUILDERS: usize = 32;
const UNITS: usize = 512;
const OUTPUT_BYTES: usize = 1024;

impl Budget {
    pub(super) fn new_builder(&mut self) -> Result<Value> {
        if self.builders.len() == BUILDERS {
            return Err(Error::Budget);
        }
        let handle = self.builders.len() as u8;
        self.builders.push(None);
        Ok(Value::Builder(handle))
    }

    fn builder_slot(&mut self, value: Value) -> Result<&mut Option<Vec<u16>>> {
        let Value::Builder(i) = value else {
            return Err(Bad);
        };
        self.builders.get_mut(usize::from(i)).ok_or(Bad)
    }

    fn builder(&mut self, value: Value) -> Result<&mut Vec<u16>> {
        self.builder_slot(value)?.as_mut().ok_or(Bad)
    }

    fn append(&mut self, target: Value, units: &[u16]) -> Result<()> {
        self.charge(units.len() * 2)?;
        let current = self.builder(target)?;
        if units.len() > UNITS - current.len() {
            return Err(Error::Budget);
        }
        current.extend_from_slice(units);
        Ok(())
    }

    fn copy_units(&mut self, value: Value) -> Result<Vec<u16>> {
        let len = self.builder(value)?.len();
        self.charge(len * 2)?;
        Ok(self.builder(value)?.clone())
    }
}

// Java uses signed decimal values by default. Restrict the accepted digits
// to ASCII and reject unsupported radices and overflow transactionally.
fn parse(text: &str, radix: i32) -> Result<i32> {
    if !(2..=36).contains(&radix) || !text.is_ascii() {
        return Err(Bad);
    }
    i32::from_str_radix(text, radix as u32).map_err(|_| Bad)
}

fn units(text: &str) -> Result<Vec<u16>> {
    let items: Vec<_> = text.encode_utf16().take(UNITS + 1).collect();
    if items.len() > UNITS {
        return Err(Error::Budget);
    }
    Ok(items)
}

fn read<'a>(
    state: &'a State,
    p: &'a Program,
    value: Value,
    b: &mut Budget,
) -> Result<Cow<'a, str>> {
    let text = value.string_ref(p, state)?;
    b.charge(text.len())?;
    Ok(text)
}

pub(super) fn substring(text: &str, start: i32, end: Option<i32>) -> Result<String> {
    let data = units(text)?;
    let stop = end.unwrap_or(data.len() as i32);
    let index = |n| usize::try_from(n).map_err(|_| Bad);
    let slice = data.get(index(start)?..index(stop)?).ok_or(Bad)?;
    // A split surrogate would not be representable by the shell's UTF-8 text.
    String::from_utf16(slice).map_err(|_| Bad)
}

impl State {
    /// Only a syntax or overflow failure of a supported decimal string is a
    /// NumberFormatException. Invalid handles, unimplemented Unicode digits
    /// and budget failures must abort the event without applying a fallback.
    pub(super) fn guarded_decimal(
        &self,
        p: &Program,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<i32>> {
        let [value] = args else {
            return Err(Bad);
        };
        let text = read(self, p, *value, b)?;
        if !text.is_ascii() {
            return Err(Bad);
        }
        Ok(text.parse::<i32>().ok())
    }

    pub(super) fn text_operation(
        &mut self,
        p: &Program,
        op: StringOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use StringOp::*;
        let arg = |i| args.get(i).copied().ok_or(Bad);
        let first = arg(0)?;
        let result = match op {
            Empty | Capacity | FromString => {
                let initial = match op {
                    Capacity => {
                        let size = usize::try_from(arg(1)?.int()?).map_err(|_| Bad)?;
                        if size > UNITS {
                            return Err(Error::Budget);
                        }
                        // Hints never control the size of a native allocation.
                        Vec::new()
                    }
                    FromString => units(&read(self, p, arg(1)?, b)?)?,
                    _ => Vec::new(),
                };
                let slot = b.builder_slot(first)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(initial);
                return Ok(None);
            }
            AppendLong => {
                // At most nineteen decimal digits plus the sign. Append
                // atomically, without an intermediate String or UTF-16 Vec.
                let value = wide::value(&args[1..])?;
                let mut magnitude = value.unsigned_abs();
                let mut digits = [0u16; 20];
                let mut start = digits.len();
                loop {
                    start -= 1;
                    digits[start] = u16::from(b'0') + (magnitude % 10) as u16;
                    magnitude /= 10;
                    if magnitude == 0 {
                        break;
                    }
                }
                if value < 0 {
                    start -= 1;
                    digits[start] = u16::from(b'-');
                }
                b.append(first, &digits[start..])?;
                return Ok(Some(first));
            }
            AppendInt | AppendChar | AppendBool | AppendString | AppendSequence => {
                let x = arg(1)?;
                let added = match op {
                    AppendInt => units(&x.int()?.to_string())?,
                    AppendChar => vec![u16::try_from(x.int()?).map_err(|_| Bad)?],
                    AppendBool => units(match x.int()? {
                        0 => "false",
                        1 => "true",
                        _ => return Err(Bad),
                    })?,
                    _ if x == Value::Int(0) => units("null")?,
                    AppendSequence if matches!(x, Value::Builder(_)) => b.copy_units(x)?,
                    AppendSequence => units(&read(self, p, x.snapshot(self)?, b)?)?,
                    AppendString => units(&read(self, p, x, b)?)?,
                    _ => return Err(Bad),
                };
                b.append(first, &added)?;
                return Ok(Some(first));
            }
            Length => return Ok(Some(Value::Int(b.builder(first)?.len() as i32))),
            ToString => String::from_utf16(&b.copy_units(first)?).map_err(|_| Bad)?,
            ParseDecimal | ParseRadix => {
                let radix = if op == ParseDecimal {
                    10
                } else {
                    arg(1)?.int()?
                };
                return Ok(Some(Value::Int(parse(&read(self, p, first, b)?, radix)?)));
            }
            Substring | Suffix => {
                let end = if op == Suffix {
                    None
                } else {
                    Some(arg(2)?.int()?)
                };
                substring(&read(self, p, first, b)?, arg(1)?.int()?, end)?
            }
            Trim => read(self, p, first, b)?
                .trim_matches(|c| c <= '\u{20}')
                .to_string(),
            StartsWith | EndsWith | Concat => {
                let left = read(self, p, first, b)?;
                let right = read(self, p, arg(1)?, b)?;
                if op != Concat {
                    let yes = if op == StartsWith {
                        left.starts_with(right.as_ref())
                    } else {
                        left.ends_with(right.as_ref())
                    };
                    return Ok(Some(Value::Int(i32::from(yes))));
                }
                if left.len() + right.len() > OUTPUT_BYTES {
                    return Err(Error::Budget);
                }
                left.into_owned() + right.as_ref()
            }
        };
        b.charge(result.len())?;
        if result.len() > OUTPUT_BYTES || result.encode_utf16().count() > UNITS {
            return Err(Error::Budget);
        }
        if !result.is_empty()
            && (result
                .split('\n')
                .any(|line| !line.is_empty() && !crate::xml::visible(line, OUTPUT_BYTES))
                || result.split('\n').count() > 16
                || result.contains(['\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}']))
        {
            return Err(Bad);
        }
        Ok(Some(self.keep_text(&result, &mut b.live)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Activity {
        crate::Package::inspect(include_bytes!("../../tests/counter/Counter.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn append_long_decodes_signed_pairs_and_preserves_text_on_failure() {
        use StringOp::*;
        let mut app = context();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let id = b.new_builder().unwrap();
        s.text_operation(p, Empty, &[id], &mut b).unwrap();
        for value in [i64::MIN, -1, 0, i64::MAX] {
            let [lo, hi] = wide::words(value);
            assert_eq!(
                s.text_operation(p, AppendLong, &[id, lo, hi], &mut b),
                Ok(Some(id))
            );
        }
        let before = b.copy_units(id).unwrap();
        assert_eq!(
            String::from_utf16(&before).unwrap(),
            "-9223372036854775808-109223372036854775807"
        );
        let [lo, hi] = wide::words(1);
        for args in [
            &[id, lo][..],
            &[id, Value::Int(0), hi],
            &[id, hi, lo],
            &[id, lo, hi, hi],
        ] {
            assert_eq!(s.text_operation(p, AppendLong, args, &mut b), Err(Bad));
        }
        assert_eq!(b.copy_units(id).unwrap(), before);
        b.append(id, &vec![48; UNITS - before.len() - 1]).unwrap();
        let [lo, hi] = wide::words(10);
        assert_eq!(
            s.text_operation(p, AppendLong, &[id, lo, hi], &mut b),
            Err(Error::Budget)
        );
        assert_eq!(b.builder(id).unwrap().len(), UNITS - 1);
    }

    #[test]
    fn only_completed_builder_snapshots_survive_mutation_or_a_callback() {
        use StringOp::*;
        let mut app = context();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let id = b.new_builder().unwrap();
        assert!(!id.matches(Field::String));
        assert_eq!(b.append(id, &[65]), Err(Bad));
        assert_eq!(s.text_operation(p, Empty, &[id], &mut b), Ok(None));
        assert_eq!(s.text_operation(p, Empty, &[id], &mut b), Err(Bad));
        s.text_operation(p, AppendChar, &[id, Value::Int(0xd83d)], &mut b)
            .unwrap();
        assert_eq!(s.text_operation(p, ToString, &[id], &mut b), Err(Bad));
        s.text_operation(p, AppendChar, &[id, Value::Int(0xde42)], &mut b)
            .unwrap();
        let old = s
            .text_operation(p, ToString, &[id], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(
            s.text_operation(p, Length, &[id], &mut b),
            Ok(Some(Value::Int(2)))
        );
        s.text_operation(p, AppendSequence, &[id, id], &mut b)
            .unwrap();
        s.text_operation(p, AppendBool, &[id, Value::Int(1)], &mut b)
            .unwrap();
        let new = s
            .text_operation(p, ToString, &[id], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(old.text(p, s).unwrap(), "🙂");
        assert_eq!(new.text(p, s).unwrap(), "🙂🙂true");
        assert_eq!(Budget::new(s).unwrap().builder(id), Err(Bad));
    }

    #[test]
    fn builder_allocation_output_and_scan_limits_are_independent() {
        let mut app = context();
        let mut b = Budget::new(&app.state).unwrap();
        let id = b.new_builder().unwrap();
        app.state
            .text_operation(&app.program, StringOp::Empty, &[id], &mut b)
            .unwrap();
        b.append(id, &[65; UNITS]).unwrap();
        assert_eq!(b.append(id, &[66]), Err(Error::Budget));
        assert_eq!(b.builder(id).unwrap().len(), UNITS);
        for _ in 1..BUILDERS {
            b.new_builder().unwrap();
        }
        assert_eq!(b.new_builder(), Err(Error::Budget));
        b.text_bytes = UNITS * 2 - 1;
        assert_eq!(b.copy_units(id), Err(Error::Budget));
        assert_eq!(b.builder(Value::This), Err(Bad));
    }

    #[test]
    fn signed_integer_boundaries_are_exact_and_do_not_allow_implicit_trim() {
        assert_eq!(parse("-2147483648", 10), Ok(i32::MIN));
        assert_eq!(parse("+7FffFFFF", 16), Ok(i32::MAX));
        assert_eq!(parse("101", 2), Ok(5));
        for text in [
            "",
            "+",
            "−1",
            "1e3",
            " 2",
            "1 ",
            "2147483648",
            "-2147483649",
        ] {
            assert_eq!(parse(text, 10), Err(Bad));
        }
        for radix in [0, 1, 37, i32::MIN] {
            assert_eq!(parse("1", radix), Err(Bad));
        }
    }

    #[test]
    fn substring_offsets_are_utf16_with_validated_boundaries() {
        assert_eq!(substring("5✨🙂9", 2, Some(4)).as_deref(), Ok("🙂"));
        assert_eq!(substring("5✨🙂9", 4, None).as_deref(), Ok("9"));
        assert_eq!(substring("5✨🙂9", 5, None).as_deref(), Ok(""));
        for (start, end) in [(0, 3), (3, 5), (1, 6), (4, 2), (-1, 1)] {
            assert_eq!(substring("5✨🙂9", start, Some(end)), Err(Bad));
        }
    }
}
