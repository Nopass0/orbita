//! Calculator-owned state and actions, independent of the desktop and SDK.

mod history;

use alloc::string::String;
use core::fmt::Write;

use orbita_calc::{
    CalcError, Mode, Number,
    editor::{EXPRESSION_CAPACITY, EditError, Editor},
};

use history::History;

/// Maximum clipboard payload accepted before expression validation.
pub(crate) const PASTE_LIMIT: usize = EXPRESSION_CAPACITY * 2;

// The compact native view has three function slots. One set of tokens drives
// both the labels and the exact bytes accepted from the registered controls.
const FUNCTIONS: [[&str; 3]; 6] = [
    ["sin(", "cos(", "tan("],
    ["asin(", "acos(", "atan("],
    ["sqrt(", "cbrt(", "^"],
    ["ln(", "log(", "exp("],
    ["pi", "e", "!"],
    ["abs(", "^2", "^(-1)"],
];

/// A semantic action translated by a window's keyboard, markup or clipboard adapter.
pub enum Action<'a> {
    /// Append one atomic edit from keyboard text or a registered keypad key.
    Text(&'a str),
    /// Append up to 256 raw clipboard bytes; outer ASCII spaces are ignored.
    Paste(&'a str),
    /// Delete one byte from the end of the ASCII expression.
    Backspace,
    /// Clear the expression without erasing past calculations.
    Clear,
    /// Change arithmetic mode or angle unit without discarding the expression.
    Mode(Mode),
    /// Show the next group of scientific controls.
    NextFunctions,
    /// Insert one of the three currently displayed function tokens.
    Function(usize),
    /// Evaluate the expression in the selected mode.
    Submit,
    /// Recall an older result, saving the unfinished expression on first recall.
    Older,
    /// Recall a newer result or restore the original unfinished expression.
    Newer,
    /// Request copy text; never accesses the system clipboard directly.
    Copy,
}

/// A response for the caller to handle; no desktop service is invoked.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    /// No external action is needed; the caller can read the updated session.
    None,
    /// Send these exact bytes to the clipboard when the caller has permission.
    Copy(&'a str),
}

/// Localizable display state; it carries no style, geometry, or translated labels.
#[derive(Debug, PartialEq, Eq)]
pub enum Display<'a> {
    /// No result or error is present.
    Empty,
    /// The full formatted result, without display truncation.
    Value(&'a str),
    /// The expression was retained, but did not evaluate successfully.
    CalculationError(CalcError),
    /// The previous expression and result were retained after a rejected edit.
    InputError(EditError),
}

/// One calculator window's state with at most sixteen successful calculations.
///
/// This model owns neither a window nor a clipboard. A caller routes focus
/// and input, handles any copy request, and localizes the typed display errors.
#[derive(Default)]
pub struct Session {
    editor: Editor,
    history: History,
    function_page: usize,
    formatted: String,
    input_error: Option<EditError>,
    presentation_generation: u64,
}

impl Session {
    /// Returns the monotonic model generation, or `None` after exhaustion.
    ///
    /// Callers may accept view input only for an available matching generation.
    /// Exhaustion never re-enables a stale view; other session actions still work.
    pub(crate) fn presentation_generation(&self) -> Option<u64> {
        (self.presentation_generation != u64::MAX).then_some(self.presentation_generation)
    }

    /// Returns the selection associated with the current input or history entry.
    pub fn mode(&self) -> Mode {
        self.editor.mode()
    }

    /// Current function tokens in button order, including the opening parenthesis.
    pub fn functions(&self) -> [&'static str; 3] {
        FUNCTIONS[self.function_page]
    }

    /// One-based position of the function group and number of available groups.
    pub fn function_page(&self) -> (usize, usize) {
        (self.function_page + 1, FUNCTIONS.len())
    }

    /// Borrows the current expression, which is limited to 128 ASCII bytes.
    pub fn expression(&self) -> &str {
        self.editor.expression()
    }

    /// Returns the result, typed error or empty state without formatting per frame.
    pub fn display(&self) -> Display<'_> {
        if let Some(error) = self.input_error {
            return Display::InputError(error);
        }
        match self.editor.value() {
            Some(Ok(_)) => Display::Value(&self.formatted),
            Some(Err(error)) => Display::CalculationError(error),
            None => Display::Empty,
        }
    }

    /// Returns the number of stored successful calculations (at most
    /// [`Self::history_capacity`]).
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Returns the maximum number of calculations kept in history.
    pub fn history_capacity(&self) -> usize {
        history::LIMIT
    }

    /// Returns whether the older-history control can advance.
    pub fn has_older(&self) -> bool {
        self.history.has_older()
    }

    /// Returns whether the newer-history control can advance or restore the draft.
    pub fn has_newer(&self) -> bool {
        self.history.has_newer()
    }

    /// Applies one `action` and returns an optional external copy request.
    ///
    /// A rejected edit does not advance history or mutate the expression.
    /// Any non-copy action invalidates an older model presentation, including
    /// rejected edits that may change the visible error. Copy only borrows
    /// bytes from this session and does not access a host service.
    ///
    /// ```
    /// use calculator::session::{Action, Outcome, Session};
    /// let mut calc = Session::default();
    /// calc.apply(Action::Paste("0,1 + 0.2"));
    /// calc.apply(Action::Submit);
    /// assert_eq!(calc.apply(Action::Copy), Outcome::Copy("0.3"));
    /// ```
    pub fn apply(&mut self, action: Action<'_>) -> Outcome<'_> {
        if !matches!(action, Action::Copy) {
            self.presentation_generation = self.presentation_generation.saturating_add(1);
        }
        match action {
            Action::Text(text) => self.append(text),
            Action::Paste(text) if text.len() <= PASTE_LIMIT => self.append(text.trim_matches(' ')),
            Action::Paste(_) => self.input_error = Some(EditError::Full),
            Action::Backspace => {
                self.input_error = None;
                if self.editor.backspace() {
                    self.history.detach();
                }
            }
            Action::Clear => {
                self.editor.clear();
                self.input_error = None;
                self.history.detach();
            }
            Action::Mode(mode) => {
                if mode != self.mode() {
                    self.editor.set_mode(mode);
                    self.history.detach();
                    self.input_error = None;
                }
            }
            Action::NextFunctions => {
                self.function_page = (self.function_page + 1) % FUNCTIONS.len();
            }
            Action::Function(slot) => {
                if let Some(token) = self.functions().get(slot) {
                    // Promote exact input only when the whole edit can succeed.
                    let mut edit = self.editor.clone();
                    if edit.mode() == Mode::Decimal {
                        edit.set_mode(Mode::Degrees);
                    }
                    self.input_error = edit.append(token).err();
                    if self.input_error.is_none() {
                        self.editor = edit;
                        self.history.detach();
                    }
                }
            }
            Action::Submit => {
                self.input_error = None;
                if let Ok(number) = self.editor.submit_value() {
                    self.history.record(&self.editor);
                    self.format(number);
                }
            }
            Action::Older => {
                if let Some(editor) = self.history.older(&self.editor) {
                    self.restore(editor);
                }
            }
            Action::Newer => {
                if let Some(editor) = self.history.newer() {
                    self.restore(editor);
                }
            }
            Action::Copy => {
                let value = if matches!(self.editor.value(), Some(Ok(_))) {
                    &self.formatted
                } else {
                    self.editor.expression()
                };
                return Outcome::Copy(value);
            }
        }
        Outcome::None
    }

    /// Appends printable `text` atomically. Control bytes never become input.
    fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.input_error = if text.len() > EXPRESSION_CAPACITY - self.editor.expression().len() {
            Some(EditError::Full)
        } else if text.bytes().any(|byte| byte.is_ascii_control()) {
            Some(EditError::UnsupportedInput)
        } else {
            self.editor.append(text).err()
        };
        if self.input_error.is_none() {
            self.history.detach();
        }
    }

    /// Restores a saved `editor` and refreshes any cached result.
    fn restore(&mut self, editor: Editor) {
        self.editor = editor;
        self.input_error = None;
        if let Some(Ok(number)) = self.editor.value() {
            self.format(number);
        }
    }

    /// Formats `number` once into a buffer reused across recalculations.
    fn format(&mut self, number: Number) {
        self.formatted.clear();
        let _ = write!(self.formatted, "{number}");
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod extra_tests {
    use super::{Action, Session};

    #[test]
    fn history_len_tracks_submits_and_survives_clear() {
        let mut calc = Session::default();
        assert_eq!(calc.history_len(), 0);
        assert_eq!(calc.history_capacity(), 16);

        calc.apply(Action::Text("1+1"));
        calc.apply(Action::Submit);
        assert_eq!(calc.history_len(), 1);

        calc.apply(Action::Clear);
        assert_eq!(calc.history_len(), 1);

        calc.apply(Action::Text("2+2"));
        calc.apply(Action::Submit);
        assert_eq!(calc.history_len(), 2);

        calc.apply(Action::Clear);
        assert_eq!(calc.history_len(), 2);
        assert_eq!(calc.history_capacity(), 16);
    }
}
