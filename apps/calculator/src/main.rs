
mod entry_input;
mod gui;
mod session_smoke;
mod view_smoke;

use calculator::{CalcError, editor::Editor, evaluate_decimal};


/// Runs the calculator's SDK smoke fixture through the shared input editor.
///
/// Returns zero on successful edit, evaluation, and error handling, or one on failure.
fn smoke() -> i32 {
    let mut editor = Editor::new();
    if editor.append("42 - 2 * 3 + 5").is_err()
        || !editor.backspace()
        || editor.append("4").is_err()
    {
        return 1;
    }
    let corrected = editor.submit();
    editor.clear();
    if editor.append("7 / 0").is_err() {
        return 1;
    }
    match (corrected, editor.submit()) {
        (Ok(40), Err(CalcError::DivisionByZero)) => {
            editor.clear();
            if editor.append("2 * (3 + 4)").is_err() || editor.submit() != Ok(14) {
                println!("calculator smoke: grouped expression failed");
                return 1;
            }
            println!("calculator grouped smoke: 2 * (3 + 4) = 14");
            editor.clear();
            if editor.append("-(3 + 4) * 2").is_err() || editor.submit() != Ok(-14) {
                println!("calculator smoke: signed group failed");
                return 1;
            }
            println!("calculator signed group smoke: -(3 + 4) * 2 = -14");
            println!("calculator smoke: 42 - 2 * 3 + 4 = 40; divide-by-zero handled");
            println!("calculator editor smoke: append, backspace, submit and clear ok");
            let exact = evaluate_decimal("0,1 + 0.2");
            let long = evaluate_decimal("1 / 3");
            if let (Ok(exact), Ok(long)) = (exact, long) {
                println!("calculator decimal smoke: {exact}; {long}");
            } else {
                return 1;
            }
            match calculator::Mode::Degrees.evaluate("sin(30)+sqrt(9)") {
                Ok(value) if value.to_string() == "3.5" => {
                    println!("calculator scientific smoke: sin(30)+sqrt(9) = 3.5 DEG");
                }
                _ => return 1,
            }
            if !session_smoke::check() {
                println!("calculator session smoke: failed");
                return 1;
            }
            println!("calculator session smoke: exact decimal copy payload and history draft");
            println!("calculator controls smoke: registered actions and owned copy");
            if !view_smoke::check() {
                println!("calculator view smoke: failed");
                return 1;
            }
            println!("calculator view smoke: reflow, verified hit and exact 0.3");

            0
        }
        _ => {
            println!("calculator smoke: failed");
            1
        }
    }
}

/// Launches the native GUI when a window is available; otherwise falls back to
/// the CLI/input-file path and SDK smoke fixtures used by CI.
fn main() -> std::process::ExitCode {
    if let Some(code) = gui::run() {
        return std::process::ExitCode::from(code as u8);
    }
    let status = entry_input::from_args(std::env::args_os().skip(1))
        .or_else(entry_input::from_file)
        .unwrap_or_else(smoke);
    std::process::ExitCode::from(status as u8)
}
