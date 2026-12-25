//! Bounded command-line and legacy file input for the console calculator.

use calculator::{
    CalcError, Mode, Number,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};
use std::{ffi::OsString, fs::File, io::{ErrorKind, Read}, path::Path};

/// The input file consumed by the current command-line adapter.
const PATH: &str = "/home/calculator.txt";
const UTF8_BOM: &[u8; 3] = b"\xef\xbb\xbf";
// BOM, four-byte scientific mode prefix and one overflow sentinel.
const FILE_READ_CAPACITY: usize = EXPRESSION_CAPACITY + UTF8_BOM.len() + 4 + 1;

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
    read_path(Path::new(PATH), true)
}

fn read_path(path: &Path, fallback_if_missing: bool) -> Option<i32> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if fallback_if_missing && e.kind() == ErrorKind::NotFound => return None,
        Err(_) => return Some(report_read_error()),
    };
    Some(match read_expression(file) {
        Ok(result) => report(result),
        Err(_) => report_read_error(),
    })
}

fn report_read_error() -> i32 {
    println!("calculator: cannot read the input file");
    2
}

/// Finish bounded input before evaluating it, so a valid prefix is never
/// mistaken for the complete expression. Interrupted reads are retried.
fn read_expression(mut source: impl Read) -> std::io::Result<Result<Number, InputError>> {
    let mut bytes = [0u8; FILE_READ_CAPACITY];
    let mut len = 0;
    while len < bytes.len() {
        match source.read(&mut bytes[len..]) {
            Ok(0) => break,
            Ok(count) => len += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(calculate(&bytes[..len]))
}

fn report(result: Result<Number, InputError>) -> i32 {
    match result {
        Ok(value) => { println!("calculator: {value}"); 0 }
        Err(error) => { let (label, status) = error.report(); println!("calculator: {label}"); status }
    }
}

#[derive(Debug, PartialEq)]
enum Invocation {
    Help,
    File(OsString),
    Expression(Result<Number, InputError>),
}

const USAGE: &str = r#"calculator usage: run calculator "expression" or run calculator --help"#;

fn invocation(mut args: impl Iterator<Item = OsString>) -> Option<Invocation> {
    let first = args.next()?;
    let next = args.next();
    if first == "--file" {
        return Some(match next {
            Some(path) if !path.is_empty() && args.next().is_none() => Invocation::File(path),
            _ => Invocation::Expression(Err(InputError::Unsupported)),
        });
    }
    if next.is_some() {
        return Some(Invocation::Expression(Err(InputError::Unsupported)));
    }
    if matches!(first.to_str(), Some("--help" | "-h")) {
        return Some(Invocation::Help);
    }
    Some(Invocation::Expression(first.to_str()
        .ok_or(InputError::InvalidUtf8)
        .and_then(|expression| calculate(expression.as_bytes()))))
}

/// Handles an expression, a named file, or an exact help switch.
/// No arguments alone request the legacy file fallback. An empty, invalid or
/// excess argument is reported rather than silently substituting file contents.
pub(super) fn from_args(args: impl Iterator<Item = OsString>) -> Option<i32> {
    invocation(args).map(|invocation| match invocation {
        Invocation::Help => {
            println!("{USAGE}");
            println!(r#"Read a chosen file: run calculator --file "path"."#);
            println!("With no arguments, read {PATH} if it exists.");
            0
        }
        Invocation::File(path) => read_path(Path::new(&path), false).unwrap_or(2),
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
                Invocation::Help | Invocation::File(_) => panic!("not an expression"),
            })
        };
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["-(3 + 4) * 2"]).unwrap().unwrap().to_string(), "-14");
        assert_eq!(args(&["0,1 + 0.2"]).unwrap().unwrap().to_string(), "0.3");
        assert_eq!(args(&["deg:sin(30)+sqrt(9)"]).unwrap().unwrap().to_string(), "3.5");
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

    #[test]
    fn explicit_file_uses_its_own_opaque_path_and_never_falls_back() {
        let run = |values: &[&str]| invocation(values.iter().copied().map(OsString::from));
        assert_eq!(run(&["--file", "total price.txt"]), Some(Invocation::File("total price.txt".into())));
        for input in [&["--file"][..], &["--file", ""], &["--file", "one", "two"]] {
            assert_eq!(run(input), Some(Invocation::Expression(Err(InputError::Unsupported))));
        }
        let found = std::env::temp_dir().join(format!(
            "orbita calculator {} {}.txt", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        let mut fixture = File::options().write(true).create_new(true).open(&found).unwrap();
        std::io::Write::write_all(&mut fixture, b"\xef\xbb\xbf7*6\r\n").unwrap();
        drop(fixture);
        let args = [OsString::from("--file"), found.clone().into_os_string()];
        let result = from_args(args.clone().into_iter());
        let bytes = std::fs::read(&found).unwrap();
        std::fs::remove_file(&found).unwrap();
        assert_eq!(result, Some(0));
        assert_eq!(bytes, b"\xef\xbb\xbf7*6\r\n");
        assert_eq!(from_args(args.into_iter()), Some(2));
        assert_eq!(read_path(&found, true), None);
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
    fn bounded_file_read_handles_short_reads_and_retries_interruptions() {
        struct Chunks<'a> {
            bytes: &'a [u8],
            interrupt_once: bool,
            offset: usize,
        }
        impl Read for Chunks<'_> {
            fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::take(&mut self.interrupt_once) {
                    return Err(ErrorKind::Interrupted.into());
                }
                let count = output.len().min(2).min(self.bytes.len() - self.offset);
                output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
                self.offset += count;
                Ok(count)
            }
        }
        let mut data = UTF8_BOM.to_vec();
        data.extend_from_slice(b"deg:0,1+0.2");
        data.resize(FILE_READ_CAPACITY - 1, b' ');
        let mut source = Chunks { bytes: &data, interrupt_once: true, offset: 0 };
        assert_eq!(read_expression(&mut source).unwrap().unwrap().to_string(), "0.3");
        assert_eq!(source.offset, FILE_READ_CAPACITY - 1);
        data.extend_from_slice(b" +99");
        let mut source = Chunks { bytes: &data, interrupt_once: false, offset: 0 };
        assert_eq!(read_expression(&mut source).unwrap(), Err(InputError::TooLong));
        assert_eq!(source.offset, FILE_READ_CAPACITY);
    }

    #[test]
    fn read_failure_does_not_evaluate_a_valid_prefix_or_trigger_fallback() {
        let bad_tail = std::io::repeat(0).take(0);
        let mut first = &b"1+2"[..];
        let mut failed = false;
        let reader = std::io::Read::chain(&mut first, ErrorAfterPrefix(&mut failed));
        assert_eq!(read_expression(reader).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert!(failed);
        assert_eq!(read_expression(bad_tail).unwrap(), Err(InputError::Calculation(CalcError::ExpectedNumber)));

        struct ErrorAfterPrefix<'a>(&'a mut bool);
        impl Read for ErrorAfterPrefix<'_> {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                *self.0 = true;
                Err(ErrorKind::PermissionDenied.into())
            }
        }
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
    fn explicit_modes_work_in_file_input() {
        assert_eq!(calculate(b"deg:sin(30) + sqrt(9)\n").unwrap().to_string(), "3.5");
        assert_eq!(calculate(b"rad:cos(pi)").unwrap().to_string(), "-1");
        assert_eq!(calculate(b"deg:log(0)"), Err(InputError::Calculation(CalcError::Domain)));
        assert_eq!(calculate(b"sin(30)"), Err(InputError::Unsupported));
    }

    #[test]
    fn transport_prefix_neither_spends_nor_extends_the_expression_limit() {
        for prefix in [&b""[..], &UTF8_BOM[..], &b"deg:"[..], &b"\xef\xbb\xbfrad:"[..]] {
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
