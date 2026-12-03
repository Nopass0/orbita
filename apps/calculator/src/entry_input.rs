//! Transitional Orbita SDK adapter until native processes receive argv/stdin.

use calculator::{
    CalcError,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};
use orbita_sdk::abi::{self, AbiStatus, nr};

/// The input file consumed by the current command-line adapter.
const PATH: &str = "/home/calculator.txt";

/// Reads one bounded expression and returns a process status, or `None`
/// when no input file exists. Reports only the result or a fixed error label,
/// never the input bytes. The caller can run the boot fixture on `None`.
///
/// For example, a file containing `9*8+7` yields `calculator: 79` and status 0.
pub(super) fn from_file() -> Option<i32> {
    let mut bytes = [0u8; EXPRESSION_CAPACITY];
    let length = abi::call(
        nr::FS_READ,
        PATH.as_ptr() as u64,
        PATH.len() as u64,
        bytes.as_mut_ptr() as u64,
        bytes.len() as u64,
    ) as i64;
    if length == AbiStatus::NotFound as i64 {
        return None;
    }
    if length == AbiStatus::BufferTooSmall as i64 {
        orbita_sdk::println!("calculator: expression must fit in 128 bytes");
        return Some(2);
    }
    let Ok(length) = usize::try_from(length) else {
        orbita_sdk::println!("calculator: cannot read the input file");
        return Some(2);
    };
    let Some(input) = bytes
        .get(..length)
        .and_then(|s| core::str::from_utf8(s).ok())
    else {
        orbita_sdk::println!("calculator: invalid text input");
        return Some(2);
    };
    let mut editor = Editor::new();
    match editor.append(input) {
        Ok(()) => {}
        Err(EditError::UnsupportedInput) => {
            orbita_sdk::println!("calculator: unsupported input");
            return Some(2);
        }
        Err(EditError::Full) => {
            orbita_sdk::println!("calculator: expression must fit in 128 bytes");
            return Some(2);
        }
    }
    Some(match editor.submit() {
        Ok(value) => {
            orbita_sdk::println!("calculator: {value}");
            0
        }
        Err(error) => {
            let label = match error {
                CalcError::ExpectedNumber => "expected a number",
                CalcError::UnexpectedToken => "unexpected token",
                CalcError::DivisionByZero => "division by zero",
                CalcError::Overflow => "integer overflow",
            };
            orbita_sdk::println!("calculator: {label}");
            1
        }
    })
}
