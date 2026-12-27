//! User process for all three Orbita Office editors.
fn main() -> std::process::ExitCode {
    if let Err(message) = office::run(std::env::args().skip(1)) {
        eprintln!("office: {message}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
