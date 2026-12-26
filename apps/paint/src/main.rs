//! Orbita Paint owns its pixels, tools and undo history in a ring 3 process.

fn main() -> std::process::ExitCode {
    if let Err(message) = paint::run(std::env::args().skip(1)) {
        eprintln!("paint: {message}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
