//! Transitional Orbita SDK adapter until native processes receive argv/stdin.

use calculator::{
    CalcError, Mode, Number,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};
use std::{fs::File, io::{ErrorKind, Read}};

/// The input file consumed by the current command-line adapter.
const PATH: &str = "/home/calculator.txt";
const UTF8_BOM: &[u8; 3] = b"\xef\xbb\xbf";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InputError {
    TooLong,
    InvalidUtf8,
    Unsupported,
    Calculation(CalcError),
}

impl InputError {
    // Each label is fixed: the input file contents never enter the log.
    fn report(self) -> (&'static str, i32) {
        match self {
            Self::TooLong => ("expression must fit in 128 bytes", 2),
            Self::InvalidUtf8 => ("invalid text input", 2),
            Self::Unsupported => ("unsupported input", 2),
            Self::Calculation(error) => (match error {
                CalcError::ExpectedNumber => "expected a number",
                CalcError::UnexpectedToken => "unexpected token",
                CalcError::UnclosedGroup => "missing closing parenthesis",
                CalcError::GroupDepth => "too many nested parentheses",
                CalcError::DivisionByZero => "division by zero",
                CalcError::Domain => "out of domain",
                CalcError::Overflow => "precision overflow",
            }, 1),
        }
    }
}

/// Evaluate at most 128 expression bytes, excluding an optional UTF-8 BOM and mode prefix.
fn calculate(bytes: &[u8]) -> Result<Number, InputError> {
    let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    // Keep existing decimal scripts exact. Like a BOM, the explicit mode
    // prefix is transport metadata outside the 128-byte expression limit.
    let (mode, bytes) = if let Some(rest) = bytes.strip_prefix(b"deg:") {
        (Mode::Degrees, rest)
    } else if let Some(rest) = bytes.strip_prefix(b"rad:") {
        (Mode::Radians, rest)
    } else {
        (Mode::Decimal, bytes)
    };
    if bytes.len() > EXPRESSION_CAPACITY {
        return Err(InputError::TooLong);
    }
    let input = std::str::from_utf8(bytes).map_err(|_| InputError::InvalidUtf8)?;
    let mut editor = Editor::new();
    editor.set_mode(mode);
    editor.append(input).map_err(|error| match error {
        EditError::UnsupportedInput => InputError::Unsupported,
        EditError::Full => InputError::TooLong,
    })?;
    editor.submit_value().map_err(InputError::Calculation)
}

/// Reads one bounded expression and returns a process status, or `None`
/// when no input file exists. Reports only the result or a fixed error label,
/// never the input bytes. The caller can run the boot fixture on `None`.
///
/// For example, a file containing `9*8+7` yields `calculator: 79` and status 0.
pub(super) fn from_file() -> Option<i32> {
    let mut bytes = Vec::new();
    // The extra byte distinguishes a complete maximum-length file from
    // a longer file. Allow for the optional BOM and four-byte mode prefix.
    let bound = (EXPRESSION_CAPACITY + UTF8_BOM.len() + 4 + 1) as u64;
    match File::open(PATH).and_then(|file| file.take(bound).read_to_end(&mut bytes)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => { println!("calculator: cannot read the input file"); return Some(2); }
        Ok(_) => {}
    }
    Some(match calculate(&bytes) {
        Ok(value) => { println!("calculator: {value}"); 0 }
        Err(error) => { let (label, status) = error.report(); println!("calculator: {label}"); status }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_one_leading_bom_and_crlf_without_changing_decimal_math() {
        for data in [&b"0,1+0.2\r\n"[..], &b"\xef\xbb\xbf0,1+0.2\r\n"[..]] {
            assert_eq!(calculate(data).unwrap().to_string(), "0.3");
        }
        assert_eq!(calculate(b"1+\xef\xbb\xbf2"), Err(InputError::Unsupported));
        assert_eq!(calculate(b"\xef\xbb\xbf\xef\xbb\xbf2"), Err(InputError::Unsupported));
        assert_eq!(calculate(b"\xef\xbb2"), Err(InputError::InvalidUtf8));
    }

    #[test]
    fn explicit_modes_work_in_file_input() {
        assert_eq!(calculate(b"deg:sin(30) + sqrt(9)\n").unwrap().to_string(), "3.5");
        assert_eq!(calculate(b"rad:cos(pi)").unwrap().to_string(), "-1");
        assert_eq!(calculate(b"deg:log(0)"), Err(InputError::Calculation(CalcError::Domain)));
        assert_eq!(calculate(b"sin(30)"), Err(InputError::Unsupported));
    }

    #[test]
    fn transport_prefix_neither_spends_nor_extends_the_expression_limit() {
        for prefix in [&b""[..], &UTF8_BOM[..]] {
            let mut data = prefix.to_vec();
            data.push(b'1');
            data.resize(prefix.len() + EXPRESSION_CAPACITY, b' ');
            assert_eq!(calculate(&data).unwrap().to_string(), "1");
            data.push(b' ');
            assert_eq!(calculate(&data), Err(InputError::TooLong));
        }
        assert_eq!(calculate(b"\xef\xbb\xbf1/0"), Err(InputError::Calculation(CalcError::DivisionByZero)));
    }
}
