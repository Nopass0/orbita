//! Bounded base-ten arithmetic without binary floats or allocation.

use core::fmt;
use crate::{Arithmetic, CalcError, parse};

const DIGITS: u32 = 36;
const FRACTION: u32 = 24;
const LIMIT: i128 = 10_i128.pow(DIGITS) - 1;

/// Signed coefficient scaled by a base-ten exponent. The display uses a point.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decimal {
    coeff: i128,
    scale: u32,
}

/// Evaluates an expression with a point or comma, arithmetic and parentheses.
/// Addition, subtraction and multiplication are exact or return an error.
/// Division rounds ties away from zero, to at most 24 fractional digits and
/// 36 significant coefficient digits. No allocation or binary float is used.
///
/// # Errors
/// Returns a typed error for invalid syntax, excessive depth, precision
/// overflow or division by zero.
pub fn evaluate_decimal(expression: &str) -> Result<Decimal, CalcError> {
    parse::<Decimal>(expression)
}

impl Decimal {
    /// Canonicalizes harmless trailing zeros and checks the precision limits.
    fn bounded(mut coeff: i128, mut scale: u32) -> Result<Self, CalcError> {
        while scale > 0 && coeff % 10 == 0 {
            coeff /= 10;
            scale -= 1;
        }
        if coeff.unsigned_abs() > LIMIT as u128 || scale > FRACTION {
            return Err(CalcError::Overflow);
        }
        Ok(Self { coeff, scale })
    }

    /// Aligns both operands to the same scale before checked addition/subtraction.
    fn add(self, rhs: Self, subtract: bool) -> Result<Self, CalcError> {
        let scale = self.scale.max(rhs.scale);
        let lhs = self.coeff.checked_mul(10_i128.pow(scale - self.scale)).ok_or(CalcError::Overflow)?;
        let rhs = rhs.coeff.checked_mul(10_i128.pow(scale - rhs.scale)).ok_or(CalcError::Overflow)?;
        let coeff = if subtract { lhs.checked_sub(rhs) } else { lhs.checked_add(rhs) };
        Self::bounded(coeff.ok_or(CalcError::Overflow)?, scale)
    }

    /// Divides via base-ten long division. The 36-digit limit leaves headroom
    /// for ten times the largest remainder and avoids a wide scaled numerator.
    fn divide(self, rhs: Self) -> Result<Self, CalcError> {
        if rhs.coeff == 0 {
            return Err(CalcError::DivisionByZero);
        }
        let lhs = self.coeff.abs();
        let divisor = rhs.coeff.abs();
        let mut coeff = lhs / divisor;
        let mut rem = lhs % divisor;
        let shift = rhs.scale as i32 - self.scale as i32;
        let mut generated = 0;
        let target = shift + FRACTION as i32;
        while generated < target && (rem != 0 || generated < shift) {
            let next_rem = rem * 10;
            let next_coeff = coeff * 10 + next_rem / divisor;
            if next_coeff > LIMIT {
                if generated < shift {
                    return Err(CalcError::Overflow);
                }
                break;
            }
            coeff = next_coeff;
            rem = next_rem % divisor;
            generated += 1;
        }
        let scale = (generated - shift) as u32;
        if rem * 2 >= divisor {
            coeff += 1;
        }
        if (self.coeff < 0) != (rhs.coeff < 0) {
            coeff = -coeff;
        }
        Self::bounded(coeff, scale)
    }
}

impl Arithmetic for Decimal {
    /// Consumes one base-ten literal, rejecting precision beyond the limits.
    fn literal(bytes: &mut &[u8], negative: bool) -> Result<Self, CalcError> {
        let mut coeff = 0i128;
        let mut scale = 0u32;
        let mut separator = false;
        let mut digits = false;
        while let Some((&c, rest)) = bytes.split_first() {
            match c {
                b'0'..=b'9' => {
                    coeff = coeff * 10 + i128::from(c - b'0');
                    if coeff > LIMIT {
                        return Err(CalcError::Overflow);
                    }
                    digits = true;
                    if separator {
                        scale += 1;
                        if scale > FRACTION {
                            return Err(CalcError::Overflow);
                        }
                    }
                }
                b'.' | b',' if !separator => separator = true,
                _ => break,
            }
            *bytes = rest;
        }
        if !digits {
            return Err(CalcError::ExpectedNumber);
        }
        Self::bounded(if negative { -coeff } else { coeff }, scale)
    }

    /// Applies one of the four parsed binary operators without wrapping.
    fn binary(self, op: u8, rhs: Self) -> Result<Self, CalcError> {
        match op {
            b'+' => self.add(rhs, false),
            b'-' => self.add(rhs, true),
            b'*' => Self::bounded(self.coeff.checked_mul(rhs.coeff).ok_or(CalcError::Overflow)?, self.scale + rhs.scale),
            _ => self.divide(rhs),
        }
    }

    /// Negates the symmetric coefficient; zero has no negative representation.
    fn negate(self) -> Result<Self, CalcError> {
        Ok(Self { coeff: -self.coeff, scale: self.scale })
    }
}

impl fmt::Display for Decimal {
    /// Writes plain decimal text, including any leading fractional zeros.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scale == 0 {
            return write!(f, "{}", self.coeff);
        }
        if self.coeff < 0 {
            f.write_str("-")?;
        }
        let magnitude = self.coeff.abs();
        let power = 10_i128.pow(self.scale);
        write!(f, "{}.{:0width$}", magnitude / power, magnitude % power, width = self.scale as usize)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::ToString;

    #[test]
    fn decimals_support_exact_values_and_rounded_division() {
        for (input, expected) in [
            ("0,1 + 0.2", "0.3"),
            ("2 * (.123456789012345678901234 + 0,000000000000000000000001)", "0.24691357802469135780247"),
            ("12 / 7.5", "1.6"),
            ("(4,5 - 5) * -2", "1"),
            ("1 / 3", "0.333333333333333333333333"),
            ("-2 / 3", "-0.666666666666666666666667"),
            ("0.000000000000000000000001 / 2", "0.000000000000000000000001"),
            ("-0.000000000000000000000001 / 3", "0"),
            ("0.000000000000000000000001 / 0.000000000000000000000001", "1"),
            ("999999999999999999999999999999999999 / 1", "999999999999999999999999999999999999"),
        ] {
            assert_eq!(evaluate_decimal(input).unwrap().to_string(), expected, "{input}");
        }
    }

    #[test]
    fn invalid_inputs_fail_explicitly() {
        for (input, error) in [
            (".", CalcError::ExpectedNumber),
            ("1,2.3", CalcError::UnexpectedToken),
            ("1 / -0,0", CalcError::DivisionByZero),
            ("0.0000000000000000000000001", CalcError::Overflow),
            ("999999999999999999999999999999999999 / 0.1", CalcError::Overflow),
            ("0.000000000000000000000001 * 0.1", CalcError::Overflow),
        ] {
            assert_eq!(evaluate_decimal(input), Err(error), "{input}");
        }
    }
}
