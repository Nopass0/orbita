//! Bounded command-line and legacy file input for the console calculator.

use calculator::{
    CalcError, Decimal,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};
use std::{ffi::OsString, fs::File, io::{ErrorKind, Read}};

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
                CalcError::Overflow => "precision overflow",
            }, 1),
        }
    }
}

/// Evaluate at most 128 expression bytes, excluding one optional UTF-8 BOM.
fn calculate(bytes: &[u8]) -> Result<Decimal, InputError> {
    let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    if bytes.len() > EXPRESSION_CAPACITY {
        return Err(InputError::TooLong);
    }
    let input = std::str::from_utf8(bytes).map_err(|_| InputError::InvalidUtf8)?;
    let mut editor = Editor::new();
    editor.append(input).map_err(|error| match error {
        EditError::UnsupportedInput => InputError::Unsupported,
        EditError::Full => InputError::TooLong,
    })?;
    editor.submit_decimal().map_err(InputError::Calculation)
}

/// Reads one bounded expression and returns a process status, or `None`
/// when no input file exists. Reports only the result or a fixed error label,
/// never the input bytes. The caller can run the boot fixture on `None`.
///
/// For example, a file containing `9*8+7` yields `calculator: 79` and status 0.
pub(super) fn from_file() -> Option<i32> {
    let mut bytes = Vec::new();
    // The extra byte distinguishes a complete maximum-length file from
    // a longer file; the three BOM bytes do not consume expression capacity.
    let bound = (EXPRESSION_CAPACITY + UTF8_BOM.len() + 1) as u64;
    match File::open(PATH).and_then(|file| file.take(bound).read_to_end(&mut bytes)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => { println!("calculator: cannot read the input file"); return Some(2); }
        Ok(_) => {}
    }
    Some(report(calculate(&bytes)))
}

fn report(result: Result<Decimal, InputError>) -> i32 {
    match result {
        Ok(value) => { println!("calculator: {value}"); 0 }
        Err(error) => { let (label, status) = error.report(); println!("calculator: {label}"); status }
    }
}

#[derive(Debug, PartialEq)]
enum Invocation {
    Help,
    Expression(Result<Decimal, InputError>),
}

const USAGE: &str = r#"calculator usage: run calculator "expression" or run calculator --help"#;

fn invocation(mut args: impl Iterator<Item = OsString>) -> Option<Invocation> {
    let first = args.next()?;
    if args.next().is_some() {
        return Some(Invocation::Expression(Err(InputError::Unsupported)));
    }
    if matches!(first.to_str(), Some("--help" | "-h")) {
        return Some(Invocation::Help);
    }
    Some(Invocation::Expression(first.to_str()
        .ok_or(InputError::InvalidUtf8)
        .and_then(|expression| calculate(expression.as_bytes()))))
}

/// Handles one expression or an exact help switch and returns its status.
/// No arguments alone request the legacy file fallback. An empty, invalid or
/// excess argument is reported rather than silently substituting file contents.
pub(super) fn from_args(args: impl Iterator<Item = OsString>) -> Option<i32> {
    invocation(args).map(|invocation| match invocation {
        Invocation::Help => {
            println!("{USAGE}");
            println!("With no arguments, read {PATH} if it exists.");
            0
        }
        Invocation::Expression(result) => report(result),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_contract_preserves_a_single_quoted_expression_and_disallows_fallback() {
        let args = |values: &[&str]| {
            invocation(values.iter().copied().map(OsString::from)).map(|invocation| match invocation {
                Invocation::Expression(result) => result,
                Invocation::Help => panic!("not an expression"),
            })
        };
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["-(3 + 4) * 2"]).unwrap().unwrap().to_string(), "-14");
        assert_eq!(args(&["0,1 + 0.2"]).unwrap().unwrap().to_string(), "0.3");
        assert_eq!(args(&["", "1"]), Some(Err(InputError::Unsupported)));
        assert_eq!(args(&[""]), Some(Err(InputError::Calculation(CalcError::ExpectedNumber))));
        assert_eq!(args(&["1/0"]), Some(Err(InputError::Calculation(CalcError::DivisionByZero))));
        let too_long = format!("1{}", " ".repeat(EXPRESSION_CAPACITY));
        assert_eq!(args(&[&too_long]), Some(Err(InputError::TooLong)));
    }

    #[test]
    fn help_is_exact_and_does_not_accept_an_extra_argument() {
        let run = |values: &[&str]| invocation(values.iter().copied().map(OsString::from));
        assert_eq!(run(&["--help"]), Some(Invocation::Help));
        assert_eq!(run(&["-h"]), Some(Invocation::Help));
        assert_eq!(run(&["--help", "1"]), Some(Invocation::Expression(Err(InputError::Unsupported))));
        assert!(matches!(run(&["--help "]), Some(Invocation::Expression(_))));
        assert!(matches!(run(&["-2"]), Some(Invocation::Expression(Ok(_)))));
        assert_eq!(from_args([OsString::from("--help")].into_iter()), Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_argument_is_not_read_lossily_or_substituted() {
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(
            invocation([OsString::from_vec(vec![0xff])].into_iter()),
            Some(Invocation::Expression(Err(InputError::InvalidUtf8)))
        );
    }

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
