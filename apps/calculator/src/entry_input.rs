//! Transitional Orbita SDK adapter until native processes receive argv/stdin.

use calculator::{
    CalcError,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};
use std::{fs::File, io::{ErrorKind, Read}};

/// The input file consumed by the current command-line adapter.
const PATH: &str = "/home/calculator.txt";

/// Reads one bounded expression and returns a process status, or `None`
/// when no input file exists. Reports only the result or a fixed error label,
/// never the input bytes. The caller can run the boot fixture on `None`.
///
/// For example, a file containing `9*8+7` yields `calculator: 79` and status 0.
pub(super) fn from_file() -> Option<i32> {
    let mut bytes = Vec::new();
    match File::open(PATH).and_then(|file| file.take(EXPRESSION_CAPACITY as u64 + 1).read_to_end(&mut bytes)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => { println!("calculator: cannot read the input file"); return Some(2); }
        Ok(n) if n > EXPRESSION_CAPACITY => {
            println!("calculator: expression must fit in 128 bytes");
            return Some(2);
        }
        Ok(_) => {}
    }
    let Ok(input) = std::str::from_utf8(&bytes) else {
        println!("calculator: invalid text input");
        return Some(2);
    };
    let mut editor = Editor::new();
    match editor.append(input) {
        Ok(()) => {}
        Err(EditError::UnsupportedInput) => {
            println!("calculator: unsupported input");
            return Some(2);
        }
        Err(EditError::Full) => {
            println!("calculator: expression must fit in 128 bytes");
            return Some(2);
        }
    }
    Some(match editor.submit_decimal() {
        Ok(value) => {
            println!("calculator: {value}");
            0
        }
        Err(error) => {
            let label = match error {
                CalcError::ExpectedNumber => "expected a number",
                CalcError::UnexpectedToken => "unexpected token",
                CalcError::UnclosedGroup => "missing closing parenthesis",
                CalcError::GroupDepth => "too many nested parentheses",
                CalcError::DivisionByZero => "division by zero",
                CalcError::Overflow => "precision overflow",
            };
            println!("calculator: {label}");
            1
        }
    })
}
