//! Numeric formatting for explicit Locale.US and ROOT. Only the bounded
//! conversions below are interpreted. A guest template is never passed
//! to a host formatting routine.
use super::*;
use crate::activity::platform::{ARGUMENTS, OUTPUT_BYTES};
use alloc::format;

const PRECISION: usize = 16;

fn separators(integer: &str, group: bool) -> String {
    let mut result = String::new();
    let digits = if let Some(s) = integer.strip_prefix('-') {
        result.push('-');
        s
    } else {
        integer
    };
    for (at, digit) in digits.bytes().enumerate() {
        if group && at > 0 && (digits.len() - at) % 3 == 0 {
            result.push(',');
        }
        result.push(char::from(digit));
    }
    result
}

fn special(n: f64) -> Option<&'static str> {
    if n.is_nan() {
        Some("NaN")
    } else if n == f64::INFINITY {
        Some("Infinity")
    } else if n == f64::NEG_INFINITY {
        Some("-Infinity")
    } else {
        None
    }
}

fn as_string(value: Boxed) -> String {
    let n = value.number();
    if let Some(s) = special(n) {
        return s.into();
    }
    let display = |exponent| match (value, exponent) {
        (Boxed::Float(x), false) => x.to_string(),
        (Boxed::Double(x), false) => x.to_string(),
        (Boxed::Float(x), true) => format!("{x:E}"),
        (Boxed::Double(x), true) => format!("{x:E}"),
    };
    let mut s = display(n != 0.0 && !(0.001..10_000_000.0).contains(&n.abs()));
    if !s.contains('.') {
        s.insert_str(s.find('E').unwrap_or(s.len()), ".0");
    }
    s
}

// Java promotes Float to Double before %f formatting. Round the shortest
// decimal spelling half up, keeping negative zero. Binary scaling or Rust's
// nearest-even formatter gives an incorrect result for e.g. 2.675.
fn fixed(n: f64, precision: usize, group: bool) -> Result<String> {
    if let Some(s) = special(n) {
        return Ok(s.into());
    }
    if precision > PRECISION {
        return Err(Error::Budget);
    }
    let rendered = n.abs().to_string();
    let (integral, fractional) = rendered.split_once('.').unwrap_or((&rendered, ""));
    let mut digits = Vec::with_capacity(integral.len() + precision + 1);
    digits.push(b'0'); // carry slot
    digits.extend_from_slice(integral.as_bytes());
    digits.extend(fractional.bytes().take(precision));
    digits.resize(integral.len() + precision + 1, b'0');
    if fractional
        .as_bytes()
        .get(precision)
        .is_some_and(|&next| next >= b'5')
    {
        for d in digits.iter_mut().rev() {
            if *d != b'9' {
                *d += 1;
                break;
            }
            *d = b'0';
        }
    }
    let start = usize::from(digits[0] == b'0');
    let split = digits.len() - precision;
    let mut out = separators(
        core::str::from_utf8(&digits[start..split]).map_err(|_| Bad)?,
        group,
    );
    if n.is_sign_negative() {
        out.insert(0, '-');
    }
    if precision > 0 {
        out.push('.');
        out.push_str(core::str::from_utf8(&digits[split..]).map_err(|_| Bad)?);
    }
    Ok(out)
}

pub(super) fn render(
    template: &str,
    args: &[Value],
    numbers: &[Boxed],
    text: impl Fn(Value) -> Result<String>,
) -> Result<String> {
    parse(template, args, |value, specifier, group, precision| {
        let number = |id: u8| numbers.get(usize::from(id)).copied().ok_or(Bad);
        match (specifier, value) {
            (_, Value::Int(0)) => Ok("null".into()),
            ('s' | 'd', Value::Integer(n)) => Ok(separators(&n.to_string(), group)),
            ('s', Value::Real(id)) => Ok(as_string(number(id)?)),
            ('s', v) => text(v),
            ('f', Value::Real(id)) => fixed(number(id)?.number(), precision.unwrap_or(6), group),
            _ => Err(Bad),
        }
    })
}

pub(in crate::activity) fn parse(
    template: &str,
    args: &[Value],
    render: impl Fn(Value, char, bool, Option<usize>) -> Result<String>,
) -> Result<String> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    let mut implicit = 0;
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
        } else if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
        } else {
            let mut which = 0;
            while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                chars.next();
                which = which * 10 + digit as usize;
                if !(1..=ARGUMENTS).contains(&which) {
                    return Err(Bad);
                }
            }
            let index = if which == 0 {
                implicit += 1;
                implicit - 1
            } else if chars.next() == Some('$') {
                which - 1
            } else {
                return Err(Bad);
            };
            let group = chars.next_if_eq(&',').is_some();
            let mut precision = None;
            if chars.next_if_eq(&'.').is_some() {
                while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                    chars.next();
                    let n = precision.unwrap_or(0) * 10 + digit as usize;
                    if n > PRECISION {
                        return Err(Error::Budget);
                    }
                    precision = Some(n);
                }
                if precision.is_none() {
                    return Err(Bad);
                }
            }
            let specifier = match chars.next() {
                Some('d') if precision.is_none() => 'd',
                Some('s') if precision.is_none() && !group => 's',
                Some('f') => 'f',
                _ => return Err(Bad),
            };
            let text = render(*args.get(index).ok_or(Bad)?, specifier, group, precision)?;
            if text.len() > OUTPUT_BYTES - out.len() {
                return Err(Error::Budget);
            }
            out.push_str(&text);
        }
        if out.len() > OUTPUT_BYTES {
            return Err(Error::Budget);
        }
    }
    Ok(out)
}
