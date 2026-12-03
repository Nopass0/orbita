#![no_std]
#![no_main]

use calculator::{CalcError, evaluate};
use orbita_sdk::println;

/// Runs the calculator's SDK smoke fixture with two fixed expressions.
///
/// Returns zero on successful evaluation and error handling, or one on failure.
fn smoke() -> i32 {
    match (evaluate("42 - 2 * 3 + 4"), evaluate("7 / 0")) {
        (Ok(40), Err(CalcError::DivisionByZero)) => {
            println!("calculator smoke: 42 - 2 * 3 + 4 = 40; divide-by-zero handled");
            0
        }
        _ => {
            println!("calculator smoke: failed");
            1
        }
    }
}

orbita_sdk::entry! {
    fn main() -> i32 {
        smoke()
    }
}
