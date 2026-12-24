#![no_std]
//! Allocation-free exact decimal and scientific arithmetic for the Orbita calculator.

mod decimal;
pub mod editor;
mod scientific;

pub use scientific::{Mode, Number};

pub use decimal::{Decimal, evaluate_decimal};

/// Maximum number of parenthesized groups inside one another.
pub const MAX_GROUP_DEPTH: usize = 16;

/// Why the calculator could not produce a result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalcError {
    /// A signed number was expected.
    ExpectedNumber,
    /// An unsupported token or extra input followed a valid number.
    UnexpectedToken,
    /// An opening parenthesis has no matching close.
    UnclosedGroup,
    /// The expression exceeded [`MAX_GROUP_DEPTH`] nested groups.
    GroupDepth,
    /// The divisor was zero.
    DivisionByZero,
    /// A function or operation has no real value for these operands.
    Domain,
    /// A literal or intermediate result did not fit the selected precision.
    Overflow,
}

/// Evaluates ASCII signed decimal integers with binary `+`, `-`, `*`, and `/`, and parentheses.
///
/// `expression` is a borrowed UTF-8 string; only ASCII digits, operators, and
/// ASCII whitespace are accepted. Multiplication and division bind tighter
/// than addition and subtraction, and operators of equal precedence associate
/// to the left. Division truncates toward zero. One unary sign may precede a literal or group.
/// Parentheses override precedence and may nest up to [`MAX_GROUP_DEPTH`].
/// Evaluation takes linear time and uses a bounded stack without allocation.
///
/// Returns the signed `i64` result on success.
///
/// # Errors
///
/// Returns a [`CalcError`] for an invalid expression, division by zero, or a
/// literal or intermediate operation outside the signed 64-bit range.
///
/// # Examples
///
/// ```
/// use orbita_calc::{evaluate, CalcError};
/// assert_eq!(evaluate("(12 + 3) * -2"), Ok(-30));
/// assert_eq!(evaluate("6 - -(2 + 1)"), Ok(9));
/// assert_eq!(evaluate("1 / 0"), Err(CalcError::DivisionByZero));
/// ```
pub fn evaluate(expression: &str) -> Result<i64, CalcError> {
    parse::<i64>(expression)
}

/// Numeric operations shared by the two evaluator modes.
trait Arithmetic: Sized {
    const FUNCTIONS: &'static [&'static [u8]] = &[];
    fn apply(self, _name: &[u8]) -> Result<Self, CalcError> {
        Err(CalcError::UnexpectedToken)
    }
    fn literal(bytes: &mut &[u8], negative: bool) -> Result<Self, CalcError>;
    fn binary(self, op: u8, rhs: Self) -> Result<Self, CalcError>;
    fn negate(self) -> Result<Self, CalcError>;
}

/// Evaluates a complete expression for the selected numeric representation.
fn parse<N: Arithmetic>(expression: &str) -> Result<N, CalcError> {
    let mut bytes = expression.as_bytes();
    let result = sum::<N>(&mut bytes, 0)?;
    if bytes.is_empty() {
        Ok(result)
    } else {
        Err(CalcError::UnexpectedToken)
    }
}

/// Consumes one additive expression at `depth`, leaving an optional closing
/// parenthesis unconsumed. Returns the checked signed result or a typed error.
fn sum<N: Arithmetic>(bytes: &mut &[u8], depth: usize) -> Result<N, CalcError> {
    let mut result = product::<N>(bytes, depth)?;
    loop {
        skip_space(bytes);
        let Some((&op, rest)) = bytes.split_first() else {
            return Ok(result);
        };
        if op == b')' {
            return Ok(result);
        }
        if !matches!(op, b'+' | b'-') {
            return Err(CalcError::UnexpectedToken);
        }
        *bytes = rest;
        result = result.binary(op, product::<N>(bytes, depth)?)?;
    }
}

/// Consumes one multiplicative term from the remaining byte slice.
/// Returns the term's value, leaving the next additive operator for the caller.
fn product<N: Arithmetic>(bytes: &mut &[u8], depth: usize) -> Result<N, CalcError> {
    let mut result = atom::<N>(bytes, depth)?;
    loop {
        skip_space(bytes);
        let Some((&op @ (b'*' | b'/'), rest)) = bytes.split_first() else {
            return Ok(result);
        };
        *bytes = rest;
        result = result.binary(op, atom::<N>(bytes, depth)?)?;
    }
}

/// Consumes one optionally signed literal or balanced group from `bytes`.
///
/// `depth` counts already open groups. Returns the value or a typed syntax,
/// depth or range error; an explicit group negation checks for overflow.
fn atom<N: Arithmetic>(bytes: &mut &[u8], depth: usize) -> Result<N, CalcError> {
    skip_space(bytes);
    let negative = match bytes.split_first() {
        Some((&sign @ (b'+' | b'-'), rest)) => {
            *bytes = rest;
            skip_space(bytes);
            sign == b'-'
        }
        _ => false,
    };
    let function = N::FUNCTIONS.iter().copied().find(|name| bytes.starts_with(name));
    if let Some(name) = function {
        *bytes = &bytes[name.len()..];
    }
    let Some(rest) = bytes.strip_prefix(b"(") else {
        if function.is_some() {
            return Err(CalcError::UnexpectedToken);
        }
        return N::literal(bytes, negative);
    };
    if depth >= MAX_GROUP_DEPTH {
        return Err(CalcError::GroupDepth);
    }
    *bytes = rest;
    let value = sum::<N>(bytes, depth + 1)?;
    *bytes = bytes.strip_prefix(b")").ok_or(CalcError::UnclosedGroup)?;
    let value = match function {
        Some(name) => value.apply(name)?,
        None => value,
    };
    if negative {
        value.negate()
    } else {
        Ok(value)
    }
}

impl Arithmetic for i64 {
    fn literal(bytes: &mut &[u8], negative: bool) -> Result<Self, CalcError> {
        literal(bytes, negative)
    }
    fn binary(self, op: u8, rhs: Self) -> Result<Self, CalcError> {
        match op {
            b'+' => self.checked_add(rhs),
            b'-' => self.checked_sub(rhs),
            b'*' => self.checked_mul(rhs),
            _ if rhs == 0 => return Err(CalcError::DivisionByZero),
            _ => self.checked_div(rhs),
        }.ok_or(CalcError::Overflow)
    }
    fn negate(self) -> Result<Self, CalcError> {
        self.checked_neg().ok_or(CalcError::Overflow)
    }
}

/// Consumes decimal digits from `bytes` using the parsed `negative` sign.
///
/// Accumulates negative literals directly to allow `i64::MIN`. Returns the
/// signed value or a typed missing-number or range error.
fn literal(bytes: &mut &[u8], negative: bool) -> Result<i64, CalcError> {
    let Some(b'0'..=b'9') = bytes.first() else {
        return Err(CalcError::ExpectedNumber);
    };
    let mut value = 0i64;
    while let Some((&digit @ b'0'..=b'9', rest)) = bytes.split_first() {
        let digit = i64::from(digit - b'0');
        value = value
            .checked_mul(10)
            .and_then(|v| {
                if negative {
                    v.checked_sub(digit)
                } else {
                    v.checked_add(digit)
                }
            })
            .ok_or(CalcError::Overflow)?;
        *bytes = rest;
    }
    Ok(value)
}

/// Advances the mutable input byte slice past ASCII whitespace in place.
fn skip_space(bytes: &mut &[u8]) {
    while let Some((_, rest)) = bytes.split_first().filter(|(c, _)| c.is_ascii_whitespace()) {
        *bytes = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::{CalcError::*, MAX_GROUP_DEPTH, evaluate};

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(evaluate("8 - 3 - 2"), Ok(3));
        assert_eq!(evaluate("8 / 4 * 3"), Ok(6));
        assert_eq!(evaluate("  42 -  2*3 + 4 "), Ok(40));
        assert_eq!(evaluate("3 + 5 * 2 - 9 / 2"), Ok(9));
    }

    #[test]
    fn signed_literals_and_truncation() {
        assert_eq!(evaluate("6--2"), Ok(8));
        assert_eq!(evaluate("-7 / +2"), Ok(-3));
        assert_eq!(evaluate("- 2"), Ok(-2));
        assert_eq!(evaluate("-9223372036854775808"), Ok(i64::MIN));
        assert_eq!(evaluate("9223372036854775807"), Ok(i64::MAX));
    }

    #[test]
    fn checked_arithmetic() {
        for input in [
            "9223372036854775808",
            "-9223372036854775809",
            "9223372036854775807 + 1",
            "-9223372036854775808 - 1",
            "4611686018427387904*2",
            "-9223372036854775808 / -1",
        ] {
            assert_eq!(evaluate(input), Err(Overflow), "{input}");
        }
        assert_eq!(evaluate("1 / -0"), Err(DivisionByZero));
    }

    #[test]
    fn parentheses_override_precedence_and_propagate_errors() {
        assert_eq!(evaluate("(8 - (3 + 2)) * (6 / 2)"), Ok(9));
        assert_eq!(evaluate(" 2 * ( +7 - 3 ) "), Ok(8));
        assert_eq!(evaluate("8 / (3 - 3)"), Err(DivisionByZero));
        assert_eq!(evaluate("(9223372036854775807 + 1)"), Err(Overflow));
        assert_eq!(evaluate("(2 + 3"), Err(UnclosedGroup));
        assert_eq!(evaluate("(2 + 3))"), Err(UnexpectedToken));
        assert_eq!(evaluate("(2)(3)"), Err(UnexpectedToken));
        assert_eq!(evaluate("()"), Err(ExpectedNumber));
    }

    #[test]
    fn signed_groups_respect_precedence_and_the_signed_boundary() {
        assert_eq!(evaluate("-(3+4)*2"), Ok(-14));
        assert_eq!(evaluate("6 - -(2 + 1)"), Ok(9));
        assert_eq!(evaluate("+ (2 - (-3))"), Ok(5));
        assert_eq!(evaluate("-(-9223372036854775808)"), Err(Overflow));
        assert_eq!(evaluate("-9223372036854775808"), Ok(i64::MIN));
        assert_eq!(evaluate("-(-9223372036854775807)"), Ok(i64::MAX));
        assert_eq!(evaluate("- (2"), Err(UnclosedGroup));
        assert_eq!(evaluate("--(2)"), Err(ExpectedNumber));
    }

    #[test]
    fn parentheses_limit_is_enforced_without_allocating() {
        let mut input = [b'('; 2 * MAX_GROUP_DEPTH + 3];
        input[MAX_GROUP_DEPTH] = b'1';
        input[MAX_GROUP_DEPTH + 1..].fill(b')');
        let cap = 2 * MAX_GROUP_DEPTH + 1;
        assert_eq!(
            evaluate(core::str::from_utf8(&input[..cap]).unwrap()),
            Ok(1)
        );
        input[MAX_GROUP_DEPTH] = b'(';
        input[MAX_GROUP_DEPTH + 1] = b'1';
        assert_eq!(
            evaluate(core::str::from_utf8(&input).unwrap()),
            Err(GroupDepth)
        );
    }

    #[test]
    fn rejects_invalid_or_incomplete_input() {
        for input in ["", "-", "1 +", "2 * / 3", "２"] {
            assert_eq!(evaluate(input), Err(ExpectedNumber), "{input}");
        }
        for input in ["1.0", "1 2", "1é", "1 % 2"] {
            assert_eq!(evaluate(input), Err(UnexpectedToken), "{input}");
        }
    }
}
