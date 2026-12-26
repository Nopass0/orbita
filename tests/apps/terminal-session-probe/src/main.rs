//! Run the application-side text contract without a window or PTY.
use terminal_session_probe::scrollback::Scrollback;

/// Verify that a native guest applies the same bounded UTF-8 history model.
fn main() -> std::process::ExitCode {
    let mut model = Scrollback::new(2, 64).expect("known valid test limits");
    for chunk in "obsolete\n\x1b[32mГотово\x1b[0m\r\n\x1b]0;title\x071%\r9%\n🧪 результат".as_bytes().chunks(2) {
        model.push(chunk);
    }
    model.finish();
    if !model.lines().eq(["Готово", "9%"])
        || !model.current().eq("🧪 результат".chars())
    {
        eprintln!("terminal session probe: incorrect text output");
        return std::process::ExitCode::FAILURE;
    }
    println!("terminal session probe: split UTF-8, bounded scrollback and CR updates verified");
    println!("terminal session probe: fragmented CSI and OSC skipped in preview");
    std::process::ExitCode::SUCCESS
}
