//! Application entry point for the standalone text preview and self-test.
use std::{fs::File, io, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next(), args.next()) {
        (None, None, None) => terminal_session_probe::selfcheck::run(),
        (Some(mode), Some(path), None) if mode == "preview" => {
            match preview_file(Path::new(&path)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("terminal session probe: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("usage: terminal-session-probe [preview FILE]");
            ExitCode::from(2)
        }
    }
}

fn preview_file(path: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a regular transcript file"));
    }
    let file = File::open(path)?;
    terminal_session_probe::transcript::preview(file, io::stdout().lock())
}
