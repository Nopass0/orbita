//! Scientific expressions use binary64 and bounded recursion. The exact
//! decimal path never converts to float, even when recalling history.

use crate::{CalcError, Decimal, MAX_GROUP_DEPTH, editor::EXPRESSION_CAPACITY, evaluate_decimal};
use core::{
    f64::consts::{E, FRAC_PI_2, PI},
    fmt,
};

/// Arithmetic and angular unit saved with each submitted expression.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Exact base-ten arithmetic, rounding only division.
    #[default]
    Decimal,
    /// Scientific arithmetic, trigonometric angles measured in degrees.
    Degrees,
    /// Scientific arithmetic, trigonometric angles measured in radians.
    Radians,
}

impl Mode {
    /// Advance the compact mode selector.
    pub const fn next(self) -> Self {
        match self {
            Self::Decimal => Self::Degrees,
            Self::Degrees => Self::Radians,
            Self::Radians => Self::Decimal,
        }
    }

    /// Evaluate a complete expression. Scientific input supports signed numbers
    /// with decimal point or comma and an optional exponent, `pi`, `e`, powers,
    /// factorials, grouping and unary math functions. Angles apply to direct
    /// and inverse trigonometry. Multiplication must be explicit.
    ///
    /// Scientific expressions are bounded by [`EXPRESSION_CAPACITY`] bytes and
    /// [`MAX_GROUP_DEPTH`] nested groups, function calls or powers. Invalid
    /// syntax, domain errors, overflows and division by zero return [`CalcError`].
    ///
    /// ```
    /// use orbita_calc::Mode;
    /// assert_eq!(Mode::Degrees.evaluate("sin(30)+2^3").unwrap().to_string(), "8.5");
    /// assert_eq!(Mode::Radians.evaluate("cos(pi)").unwrap().to_string(), "-1");
    /// ```
    pub fn evaluate(self, expression: &str) -> Result<Number, CalcError> {
        if self == Self::Decimal {
            return evaluate_decimal(expression).map(Number::Decimal);
        }
        let mut normalized = [0; EXPRESSION_CAPACITY];
        let bytes = normalized
            .get_mut(..expression.len())
            .ok_or(CalcError::Overflow)?;
        for (out, input) in bytes.iter_mut().zip(expression.bytes()) {
            *out = if input == b',' {
                b'.'
            } else {
                input.to_ascii_lowercase()
            };
        }
        let mut parser = Parser { bytes, mode: self };
        let result = parser.sum(0)?;
        if parser.bytes.is_empty() {
            Ok(Number::Scientific(result))
        } else {
            Err(CalcError::UnexpectedToken)
        }
    }
}

/// An evaluated result that retains its arithmetic representation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    /// A decimal result with the calculator's original precision.
    Decimal(Decimal),
    /// A finite binary64 result, rounded for display only.
    Scientific(f64),
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Decimal(value) => value.fmt(f),
            Self::Scientific(0.0) => f.write_str("0"),
            Self::Scientific(value) if !(1e-8..1e15).contains(&value.abs()) => {
                write!(f, "{value:e}")
            }
            Self::Scientific(value) => {
                // Hide last-bit artifacts such as sin(30°) = 0.49999999999999994.
                // In this interval both the scaled value and 10^places fit f64.
                let places = 14.0 - libm::floor(libm::log10(value.abs()));
                let scale = libm::pow(10.0, places);
                (libm::round(value * scale) / scale).fmt(f)
            }
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    mode: Mode,
}

fn checked(value: f64) -> Result<f64, CalcError> {
    if value.is_nan() {
        Err(CalcError::Domain)
    } else if value.is_infinite() {
        Err(CalcError::Overflow)
    } else {
        Ok(value)
    }
}

impl Parser<'_> {
    fn take(&mut self, token: u8) -> bool {
        crate::skip_space(&mut self.bytes);
        if self.bytes.first() == Some(&token) {
            self.bytes = &self.bytes[1..];
            true
        } else {
            false
        }
    }

    fn sum(&mut self, depth: usize) -> Result<f64, CalcError> {
        let mut value = self.product(depth)?;
        loop {
            if self.take(b'+') {
                value = checked(value + self.product(depth)?)?;
            } else if self.take(b'-') {
                value = checked(value - self.product(depth)?)?;
            } else {
                return Ok(value);
            }
        }
    }

    fn product(&mut self, depth: usize) -> Result<f64, CalcError> {
        let mut value = self.power(depth)?;
        loop {
            if self.take(b'*') {
                value = checked(value * self.power(depth)?)?;
            } else if self.take(b'/') {
                let divisor = self.power(depth)?;
                if divisor == 0.0 {
                    return Err(CalcError::DivisionByZero);
                }
                value = checked(value / divisor)?;
            } else {
                return Ok(value);
            }
        }
    }

    // Postfix factorial binds more tightly than exponentiation. The exponent
    // accepts a sign, but the base's unary sign applies after exponentiation.
    fn power(&mut self, depth: usize) -> Result<f64, CalcError> {
        if depth > MAX_GROUP_DEPTH {
            return Err(CalcError::GroupDepth);
        }
        let negative = !self.take(b'+') && self.take(b'-');
        crate::skip_space(&mut self.bytes);
        let mut value = self.primary(depth)?;
        if self.take(b'!') {
            if value < 0.0 || value != libm::floor(value) {
                return Err(CalcError::Domain);
            }
            if value > 170.0 {
                return Err(CalcError::Overflow);
            }
            value = (2..=value as u32).fold(1.0, |a, n| a * f64::from(n));
        }
        if self.take(b'^') {
            let exponent = self.power(depth + 1)?;
            if value == 0.0 && exponent <= 0.0 {
                return Err(if exponent == 0.0 {
                    CalcError::Domain
                } else {
                    CalcError::DivisionByZero
                });
            }
            value = checked(libm::pow(value, exponent))?;
        }
        Ok(if negative { -value } else { value })
    }

    fn primary(&mut self, depth: usize) -> Result<f64, CalcError> {
        if matches!(self.bytes.first(), Some(b'.' | b'0'..=b'9')) {
            return self.literal();
        }
        let len = self
            .bytes
            .iter()
            .take_while(|b| b.is_ascii_alphabetic())
            .count();
        let (name, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        match name {
            b"pi" => return Ok(PI),
            b"e" => return Ok(E),
            _ => {}
        }
        if !self.take(b'(') {
            return Err(if name.is_empty() {
                CalcError::ExpectedNumber
            } else {
                CalcError::UnexpectedToken
            });
        }
        let value = self.sum(depth + 1)?;
        if !self.take(b')') {
            return Err(CalcError::UnclosedGroup);
        }
        let from_rad = |a: f64| {
            if self.mode == Mode::Degrees {
                a.to_degrees()
            } else {
                a
            }
        };
        checked(match name {
            b"" => value,
            b"sin" | b"cos" | b"tan" => self.trig(name, value)?,
            b"asin" => from_rad(libm::asin(value)),
            b"acos" => from_rad(libm::acos(value)),
            b"atan" => from_rad(libm::atan(value)),
            b"sqrt" => libm::sqrt(value),
            b"sqr" => value * value,
            b"cube" => value * value * value,
            b"inv" if value == 0.0 => return Err(CalcError::DivisionByZero),
            b"inv" => 1.0 / value,
            b"sinh" => libm::sinh(value),
            b"cosh" => libm::cosh(value),
            b"tanh" => libm::tanh(value),
            b"asinh" => libm::asinh(value),
            b"acosh" => libm::acosh(value),
            b"atanh" if value.abs() >= 1.0 => return Err(CalcError::Domain),
            b"atanh" => libm::atanh(value),
            b"floor" => libm::floor(value),
            b"ceil" => libm::ceil(value),
            b"round" => libm::round(value),
            b"ten" => libm::pow(10., value),
            b"two" => libm::pow(2., value),
            b"lb" if value <= 0.0 => return Err(CalcError::Domain),
            b"lb" => libm::log2(value),
            b"cbrt" => libm::cbrt(value),
            b"ln" | b"log" if value <= 0.0 => return Err(CalcError::Domain),
            b"ln" => libm::log(value),
            b"log" => libm::log10(value),
            b"exp" => libm::exp(value),
            b"abs" => value.abs(),
            _ => return Err(CalcError::UnexpectedToken),
        })
    }

    fn literal(&mut self) -> Result<f64, CalcError> {
        let input = self.bytes;
        while matches!(self.bytes.first(), Some(b'0'..=b'9' | b'.')) {
            self.bytes = &self.bytes[1..];
        }
        if self.bytes.first() == Some(&b'e') {
            self.bytes = &self.bytes[1..];
            if matches!(self.bytes.first(), Some(b'+' | b'-')) {
                self.bytes = &self.bytes[1..];
            }
            while matches!(self.bytes.first(), Some(b'0'..=b'9')) {
                self.bytes = &self.bytes[1..];
            }
        }
        let literal = core::str::from_utf8(&input[..input.len() - self.bytes.len()])
            .map_err(|_| CalcError::ExpectedNumber)?;
        checked(
            literal
                .parse::<f64>()
                .map_err(|_| CalcError::ExpectedNumber)?,
        )
    }

    fn trig(&self, name: &[u8], value: f64) -> Result<f64, CalcError> {
        // Recognize exact quarter turns, including negative tangent poles.
        // Do not reduce large radian arguments with a rounded 2*pi.
        let angle = if self.mode == Mode::Degrees {
            libm::fmod(value, 360.0).to_radians()
        } else {
            value
        };
        let quarter = angle / FRAC_PI_2;
        if quarter.abs() <= 16.0 && quarter == libm::trunc(quarter) {
            let k = quarter as i32 & 3;
            return match name {
                b"sin" => Ok([0., 1., 0., -1.][k as usize]),
                b"cos" => Ok([1., 0., -1., 0.][k as usize]),
                _ if k & 1 != 0 => Err(CalcError::Domain),
                _ => Ok(0.0),
            };
        }
        Ok(match name {
            b"sin" => libm::sin(angle),
            b"cos" => libm::cos(angle),
            _ => libm::tan(angle),
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::ToString;

    fn assert_close(mode: Mode, input: &str, expected: f64) {
        let Number::Scientific(value) = mode.evaluate(input).unwrap() else {
            panic!()
        };
        assert!(
            (value - expected).abs() <= 1e-13 * expected.abs().max(1.0),
            "{input} = {value}"
        );
    }

    #[test]
    fn arithmetic_precedence_and_functions() {
        for (input, expected) in [
            ("asinh(sinh(1))+acosh(cosh(3))+atanh(tanh(2))", 6.),
            ("cube(2)-round(inv(2))+floor(3.5)-ceil(2.2)", 7.),
            ("ten(2)+two(3)+lb(16)", 112.),
            ("2^3^2", 512.0),
            ("-2^2", -4.0),
            ("(-2)^2", 4.0),
            ("2^-2", 0.25),
            ("2^3!", 64.0),
            ("-3!+0!", -5.0),
            ("ABS( -3 ) + sqrt(2 * 8) + cbrt(-8)", 5.0),
            ("log(100)+ln(e)+exp(0)", 4.0),
            ("1,25E-2 + .5 * 1e+2", 50.0125),
        ] {
            assert_close(Mode::Degrees, input, expected);
        }
    }

    #[test]
    fn direct_and_inverse_angles_are_consistent() {
        for (mode, input, expected) in [
            (Mode::Degrees, "sin(30) + cos(60)", 1.0),
            (Mode::Degrees, "asin(0.5)+acos(0)+atan(1)", 165.0),
            (Mode::Degrees, "sin(-450)+cos(720)", 0.0),
            (Mode::Radians, "asin(1)+acos(-1)", 1.5 * PI),
            (Mode::Radians, "tan(pi/4)+cos(pi)", 0.0),
            (Mode::Radians, "atan(tan(1.23))", 1.23),
        ] {
            assert_close(mode, input, expected);
        }
        assert_eq!(
            Mode::Degrees.evaluate("sin(30)").unwrap().to_string(),
            "0.5"
        );
        assert_eq!(Mode::Radians.evaluate("sin(pi)").unwrap().to_string(), "0");
        assert_eq!(
            Mode::Radians.evaluate("1e-20").unwrap().to_string(),
            "1e-20"
        );
    }

    #[test]
    fn domain_errors_and_nonfinite_values_never_become_results() {
        use CalcError::*;
        for (input, error) in [
            ("atanh(-1)", Domain),
            ("acosh(0)", Domain),
            ("lb(0)", Domain),
            ("inv(0)", DivisionByZero),
            ("sqrt(-1)", Domain),
            ("log(0)", Domain),
            ("ln(-1)", Domain),
            ("asin(2)", Domain),
            ("(-2)^0.5", Domain),
            ("0^0", Domain),
            ("(-1)!", Domain),
            ("1.5!", Domain),
            ("171!", Overflow),
            ("1e500", Overflow),
            ("1e200*1e200", Overflow),
            ("exp(999)", Overflow),
            ("0^-1", DivisionByZero),
            ("tan(-270)", Domain),
            ("1/cos(90)", DivisionByZero),
            ("sin 30", UnexpectedToken),
            ("sqrt(9", UnclosedGroup),
            ("2pi", UnexpectedToken),
            ("bad(2)", UnexpectedToken),
            ("1e", ExpectedNumber),
            ("12.3,4", ExpectedNumber),
            ("", ExpectedNumber),
        ] {
            assert_eq!(Mode::Degrees.evaluate(input), Err(error), "{input}");
        }
        assert_eq!(Mode::Radians.evaluate("tan(pi/2)"), Err(Domain));
    }

    #[test]
    fn recursion_and_storage_are_bounded() {
        let max = MAX_GROUP_DEPTH;
        let group = |n| std::format!("{}1{}", "abs(".repeat(n), ")".repeat(n));
        let chain = |n| std::format!("{}1", "1^".repeat(n));
        for input in [group(max), chain(max)] {
            assert_close(Mode::Degrees, &input, 1.0);
        }
        for input in [group(max + 1), chain(max + 1)] {
            assert_eq!(Mode::Degrees.evaluate(&input), Err(CalcError::GroupDepth));
        }
        assert_eq!(
            Mode::Degrees.evaluate(&"1".repeat(EXPRESSION_CAPACITY + 1)),
            Err(CalcError::Overflow)
        );
    }
}
