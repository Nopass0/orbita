/// Execution policy for one script. Strict mode is used for the CLI and for
/// host-side lifecycle code. The two web modes report errors to the page.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Mode {
    Strict,
    Classic,
    Module,
    /// Preload an HTML string as data, without JS quoting or compilation.
    Document,
    /// Run document tasks with a native microtask checkpoint between tasks.
    Tasks,
    /// Install our DOM runtime, then begin the page's own time budget.
    BeginPage,
}

/// Source and origin label, copied into the engine for the current turn.
#[derive(Clone, Copy)]
pub(crate) struct Script<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub mode: Mode,
}

impl<'a> Script<'a> {
    pub fn strict(code: &'a str) -> Self {
        Self {
            code,
            name: "orbita:runtime",
            mode: Mode::Strict,
        }
    }

    pub fn tasks() -> Self {
        Self {
            code: "__runTask",
            name: "orbita:tasks",
            mode: Mode::Tasks,
        }
    }
}
