//! Application entry point for the standalone text preview and self-test.
use std::{fs::File, io, path::Path, process::ExitCode};

const USAGE: &str = "usage: terminal-session-probe [--help | preview FILE | preview-tail ROWS FILE]";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next(), args.next(), args.next()) {
        (None, None, None, None) => terminal_session_probe::selfcheck::run(),
        (Some(help), None, None, None) if help == "--help" || help == "-h" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        (Some(mode), Some(path), None, None) if mode == "preview" => {
            match preview_file(Path::new(&path), None) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("terminal session probe: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        (Some(mode), Some(rows), Some(path), None) if mode == "preview-tail" => {
            let Some(rows) = rows.to_str().and_then(|text| text.parse::<usize>().ok())
                .filter(|rows| (1..=64).contains(rows))
            else {
                eprintln!("terminal session probe: history rows must be from 1 to 64");
                return ExitCode::from(2);
            };
            match preview_file(Path::new(&path), Some(rows)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("terminal session probe: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn preview_file(path: &Path, history: Option<usize>) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a regular transcript file"));
    }
    let file = File::open(path)?;
    let output = io::stdout().lock();
    match history {
        Some(rows) => terminal_session_probe::transcript::preview_tail(file, output, rows),
        None => terminal_session_probe::transcript::preview(file, output),
    }
}
