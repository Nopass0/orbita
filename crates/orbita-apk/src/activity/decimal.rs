//! Bounded real-number operations. DEX stores IEEE-754 bits in one word
//! (float) or an adjacent pair (double). The Rust compiler chooses the
//! native or soft-float ABI for each Orbita target. No guest FPU assembly.
use super::*;
use crate::dex::{DecimalCall, DecimalOp};

pub(super) mod formatter;
#[cfg(test)]
mod tests;

// Boxed values are event-local. Keep each java.lang.* reference distinct
// even when two boxes contain identical bits.
#[derive(Clone, Copy)]
pub(super) enum Boxed {
    Float(f32),
    Double(f64),
}

impl Boxed {
    fn number(self) -> f64 {
        match self {
            Self::Float(f) => f64::from(f),
            Self::Double(d) => d,
        }
    }
}

impl Budget {
    fn box_number(&mut self, n: Boxed) -> Result<Value> {
        let id = u8::try_from(self.boxed_numbers.len()).map_err(|_| Error::Budget)?;
        self.boxed_numbers.push(n);
        Ok(Value::Real(id))
    }
}

fn narrow(value: Value) -> Result<f32> {
    Ok(f32::from_bits(value.int()? as u32))
}

fn double(words: &[Value]) -> Result<f64> {
    Ok(f64::from_bits(wide::value(words)? as u64))
}

fn real(value: f64) -> Value {
    Value::Long(value.to_bits() as i64)
}

fn round_to_long(number: f64) -> i64 {
    // Math.round ties toward positive infinity, unlike round(). Adding
    // 0.5 before floor would also lose the low bit of large odd integers.
    let low = libm::floor(number);
    (if number - low >= 0.5 { low + 1.0 } else { low }) as i64
}

// Java propagates a single NaN. Rust's min/max would prefer the other
// operand. Order both zeroes explicitly so min(-0,+0) remains negative.
fn left_wins(a: f64, b: f64, min: bool) -> bool {
    if a.is_nan() {
        return true;
    }
    if b.is_nan() {
        return false;
    }
    if a == b {
        return a.is_sign_negative() == min;
    }
    (a < b) == min
}

impl State {
    pub(super) fn decimal_call(
        &mut self,
        p: &Program,
        op: DecimalCall,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        use DecimalCall::*;
        match (op, args) {
            (FloatBox, [f]) => b.box_number(Boxed::Float(narrow(*f)?)),
            (DoubleBox, [_, _]) => b.box_number(Boxed::Double(double(args)?)),
            // Math.abs(MIN_VALUE) returns MIN_VALUE on both integer widths.
            (AbsInt, [n]) => Ok(Value::Int(n.int()?.wrapping_abs())),
            (AbsLong, [_, _]) => Ok(Value::Long(wide::value(args)?.wrapping_abs())),
            (AbsFloat, [n]) => Ok(Value::Int(n.int()? & i32::MAX)),
            (AbsDouble, [_, _]) => Ok(Value::Long(wide::value(args)? & i64::MAX)),
            (MinInt, [x, y]) => Ok(Value::Int(x.int()?.min(y.int()?))),
            (MaxInt, [x, y]) => Ok(Value::Int(x.int()?.max(y.int()?))),
            (MinLong | MaxLong, [_, _, _, _]) => {
                let x = wide::value(&args[..2])?;
                let y = wide::value(&args[2..])?;
                Ok(Value::Long(if op == MinLong { x.min(y) } else { x.max(y) }))
            }
            (MinFloat | MaxFloat, [x, y]) => {
                let choose = left_wins(
                    f64::from(narrow(*x)?),
                    f64::from(narrow(*y)?),
                    op == MinFloat,
                );
                Ok(if choose { *x } else { *y })
            }
            (MinDouble | MaxDouble, [_, _, _, _]) => {
                let x = double(&args[..2])?;
                let y = double(&args[2..])?;
                Ok(real(if left_wins(x, y, op == MinDouble) {
                    x
                } else {
                    y
                }))
            }
            (RoundDouble, [_, _]) => Ok(Value::Long(round_to_long(double(args)?))),
            (Log, [_, _]) => Ok(real(libm::log(double(args)?))),
            (Log10, [_, _]) => Ok(real(libm::log10(double(args)?))),
            (ToDegrees, [_, _]) => Ok(real(double(args)?.to_degrees())),
            (ToRadians, [_, _]) => Ok(real(double(args)?.to_radians())),
            (FormatDefault, [text, Value::Array(id)])
            | (
                Format,
                [
                    Value::UsLocale | Value::RootLocale | Value::Locale | Value::Int(0),
                    text,
                    Value::Array(id),
                ],
            ) => {
                let symbols = if op == FormatDefault || args[0] == Value::Locale {
                    let (language, _, country) = p.resources.locale_parts();
                    formatter::Symbols::select(language, country)
                } else {
                    formatter::Symbols::ROOT
                };
                let template = text.string_ref(p, self)?;
                b.charge(template.len())?;
                let values = b.arrays.get(usize::from(*id)).ok_or(Bad)?;
                let rendered =
                    formatter::render(&template, values, &b.boxed_numbers, symbols, |v| {
                        v.text(p, self)
                    })?;
                b.charge(rendered.len())?;
                self.keep_text(&rendered, &mut b.live)
            }
            _ => Err(Bad),
        }
    }
}

impl Frame {
    fn read_double(&self, src: u8) -> Result<f64> {
        Ok(f64::from_bits(self.long(src)? as u64))
    }

    // The decoder verifies both widths. Read all operands before writing:
    // float-to-double and /2addr may alias the destination registers.
    pub(super) fn decimal_op(&mut self, op: DecimalOp) -> Result<()> {
        use DecimalOp::*;
        match op {
            Convert(code, dst, src) => {
                let wide = match code {
                    0x80 => self.long(src)? ^ i64::MIN,
                    0x83 => f64::from(self.get(src)?.int()?).to_bits() as i64,
                    0x85 => {
                        self.put(dst, Value::Int((self.long(src)? as f32).to_bits() as i32));
                        return Ok(());
                    }
                    0x86 => (self.long(src)? as f64).to_bits() as i64,
                    0x88 => narrow(self.get(src)?)? as i64,
                    0x89 => f64::from(narrow(self.get(src)?)?).to_bits() as i64,
                    0x8a => {
                        self.put(dst, Value::Int(self.read_double(src)? as i32));
                        return Ok(());
                    }
                    0x8b => self.read_double(src)? as i64,
                    0x8c => {
                        self.put(
                            dst,
                            Value::Int((self.read_double(src)? as f32).to_bits() as i32),
                        );
                        return Ok(());
                    }
                    _ => return Err(Bad),
                };
                self.put_long(dst, wide)
            }
            Math(code, dst, a, b) => {
                let x = self.read_double(a)?;
                let y = self.read_double(b)?;
                let value = match code {
                    0 => x + y,
                    1 => x - y,
                    2 => x * y,
                    3 => x / y,
                    4 => libm::fmod(x, y),
                    _ => return Err(Bad),
                };
                self.put_long(dst, value.to_bits() as i64)
            }
            Compare(nan_greater, dst, a, b) => {
                let x = self.read_double(a)?;
                let y = self.read_double(b)?;
                let result = match x.partial_cmp(&y) {
                    Some(ord) => ord as i32,
                    None if nan_greater => 1,
                    None => -1,
                };
                self.put(dst, Value::Int(result));
                Ok(())
            }
        }
    }
}
