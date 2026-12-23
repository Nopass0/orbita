use alloc::string::String;
use core::fmt::Write;

use orbita_abi::appearance::Language;
use orbita_calc::{CalcError, Mode, Number, editor::{EditError, Editor}};

use super::history::History;

use crate::{clipboard::Clipboard, input::{FrameInput, Key}};

/// Keyboard and keypad share this adapter; the arithmetic core is UI-free.
#[derive(Default)]
pub(super) struct State {
    editor: Editor,
    history: History,
    value: String,
    edit_error: Option<EditError>,
}

impl State {
    pub(super) fn mode(&self) -> Mode {
        self.editor.mode()
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode() {
            self.editor.set_mode(mode);
            self.history.detach();
            self.edit_error = None;
        }
    }

    /// Returns the current bounded, ASCII expression as a borrowed `&str`.
    pub(super) fn expression(&self) -> &str {
        self.editor.expression()
    }

    /// Returns `(&str, bool)`: cached result or localized error, and whether
    /// to apply error styling. A new expression without a result uses an empty string.
    pub(super) fn display_in(&self, lang: Language) -> (&str, bool) {
        if let Some(err) = self.edit_error {
            return (match err {
                EditError::Full => lang.text("Выражение слишком длинное", "Expression too long"),
                EditError::UnsupportedInput => lang.text("Недопустимый символ", "Invalid character"),
            }, true);
        }
        match self.editor.value() {
            Some(Ok(_)) => (&self.value, false),
            Some(Err(err)) => (match err {
                CalcError::ExpectedNumber => lang.text("Ожидается число", "Expected a number"),
                CalcError::UnexpectedToken => lang.text("Лишний символ", "Unexpected token"),
                CalcError::UnclosedGroup => lang.text("Не закрыта скобка", "Missing closing parenthesis"),
                CalcError::GroupDepth => lang.text("Слишком много скобок", "Too many nested operations"),
                CalcError::DivisionByZero => lang.text("Деление на ноль", "Division by zero"),
                CalcError::Domain => lang.text("Вне области определения", "Domain error"),
                CalcError::Overflow => lang.text("Переполнение", "Overflow"),
            }, true),
            None => ("", false),
        }
    }

    /// Returns the number of stored calculations, at most [`Self::history_capacity`].
    pub(super) fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Returns the maximum number of calculations kept in history.
    pub(super) fn history_capacity(&self) -> usize {
        self.history.capacity()
    }

    /// Returns whether a previous calculation can be recalled.
    pub(super) fn has_older(&self) -> bool {
        self.history.has_older()
    }

    /// Returns whether a newer calculation or the saved draft can be recalled.
    pub(super) fn has_newer(&self) -> bool {
        self.history.has_newer()
    }

    /// Moves one history slot in the direction given by `older: bool`.
    /// Returns `()`; when no slot exists, the editor and display are unchanged.
    pub(super) fn recall(&mut self, older: bool) {
        let next = if older { self.history.older(&self.editor) } else { self.history.newer() };
        if let Some(editor) = next {
            self.editor = editor;
            self.edit_error = None;
            if let Some(Ok(number)) = self.editor.value() {
                self.set_value(number);
            }
        }
    }

    /// Formats `number: Number` into the reused display buffer and returns `()`.
    fn set_value(&mut self, number: Number) {
        self.value.clear();
        let _ = write!(self.value, "{number}");
    }

    /// Appends `input: &str` as one atomic edit, detaching from history only
    /// when nonempty bytes are accepted. Returns `()`; failures keep the draft.
    fn append(&mut self, input: &str) {
        self.edit_error = self.editor.append(input).err();
        if self.edit_error.is_none() && !input.is_empty() {
            self.history.detach();
        }
    }

    /// Applies one keypad action. `action: &str` is an internal button label;
    /// `clipboard: &mut Clipboard` is written only for the copy action.
    /// Returns `()`; rejected edits keep the expression and set a display error.
    /// Example: `"="` evaluates the expression without clearing it.
    pub(super) fn activate(&mut self, action: &str, clipboard: &mut Clipboard) {
        self.edit_error = None;
        match action {
            "C" => {
                self.editor.clear();
                self.history.detach();
            }
            "⌫" | "BS" | "Backspace" => {
                if self.editor.backspace() {
                    self.history.detach();
                }
            }
            "=" => {
                if let Ok(number) = self.editor.submit_value() {
                    self.history.record(&self.editor);
                    self.set_value(number);
                }
            }
            "Копия" | "Копировать" => {
                let copy = if matches!(self.editor.value(), Some(Ok(_))) {
                    self.value.as_str()
                } else { self.editor.expression() };
                let _ = clipboard.set_text(copy);
            }
            _ => self.append(action),
        }
    }

    /// Processes `input: &FrameInput` from the focused window, reading or
    /// updating `clipboard: &mut Clipboard` only on the matching shortcut.
    /// Returns `()`; text is handled before Enter to preserve same-frame input.
    /// Example: Ctrl+V appends one validated clipboard edit without clearing input.
    pub(super) fn keyboard(&mut self, input: &FrameInput, clipboard: &mut Clipboard) {
        if !input.mods.ctrl && !input.mods.alt && !input.mods.logo && input.text.is_empty() {
            if input.pressed(Key::Up) {
                self.recall(true);
                return;
            }
            if input.pressed(Key::Down) {
                self.recall(false);
                return;
            }
        }
        if input.ctrl('m') {
            self.set_mode(self.mode().next());
        } else if input.ctrl('v') {
            self.append(clipboard.text().trim());
        } else if !input.mods.ctrl && !input.mods.alt && !input.mods.logo && !input.text.is_empty() {
            self.append(input.text.trim_end_matches('='));
        }
        if input.pressed(Key::Escape) {
            self.activate("C", clipboard);
            return;
        }
        if input.pressed(Key::Backspace) {
            self.activate("⌫", clipboard);
        }
        if (input.pressed(Key::Enter) || input.text.ends_with('=')) && self.edit_error.is_none() {
            self.activate("=", clipboard);
        }
        if input.ctrl('c') {
            self.activate("Копия", clipboard);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};

    #[test]
    fn comma_button_and_paste_keep_long_decimal_result() {
        let mut state = State::default();
        let mut clipboard = Clipboard::default();
        for key in ["0", ",", "1"] {
            state.activate(key, &mut clipboard);
        }
        clipboard.set_text("+.123456789012345678901234").unwrap();
        let mods = Modifiers { ctrl: true, ..Default::default() };
        state.keyboard(&FrameInput {
            keys: alloc::vec![KeyEvent { key: Key::Char('v'), down: true, mods }],
            mods,
            ..Default::default()
        }, &mut clipboard);
        state.activate("=", &mut clipboard);
        assert_eq!(state.display_in(Language::Russian), ("0.223456789012345678901234", false));
        state.activate("Копия", &mut clipboard);
        assert_eq!(clipboard.text(), "0.223456789012345678901234");
    }

    #[test]
    fn mixed_keypad_keyboard_clipboard_and_error_path() {
        let mut state = State::default();
        let mut clip = Clipboard::default();
        for k in ["-", "(", "3", "+"] { state.activate(k, &mut clip); }
        let mut input = FrameInput { text: "4)*2".into(), ..Default::default() };
        input.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
        state.keyboard(&input, &mut clip);
        assert_eq!(state.display_in(Language::Russian), ("-14", false));
        state.activate("Копия", &mut clip);
        assert_eq!(clip.text(), "-14");
        state.activate("C", &mut clip);
        let mods = Modifiers { ctrl: true, ..Default::default() };
        let pasted = FrameInput { keys: alloc::vec![KeyEvent {
            key: Key::Char('v'), down: true, mods,
        }], mods, ..Default::default() };
        state.keyboard(&pasted, &mut clip);
        assert_eq!(state.expression(), "-14");
        clip.set_text("не число").unwrap();
        state.keyboard(&pasted, &mut clip);
        assert_eq!(state.expression(), "-14");
        assert!(state.display_in(Language::Russian).1);
    }

    #[test]
    fn history_len_is_bounded_and_capacity_is_sixteen() {
        let mut state = State::default();
        let mut clip = Clipboard::default();
        assert_eq!(state.history_len(), 0);
        assert_eq!(state.history_capacity(), 16);
        for value in 0..24 {
            state.activate("C", &mut clip);
            let expression = alloc::format!("{value}+1");
            state.activate(&expression, &mut clip);
            state.activate("=", &mut clip);
        }
        assert_eq!(state.history_len(), 16);
        assert_eq!(state.history_capacity(), 16);
        assert!(state.has_older());
        assert!(!state.has_newer());
    }

    #[test]
    fn mode_shortcut_scientific_input_copy_and_draft_recall() {
        let mut state = State::default();
        let mut clipboard = Clipboard::default();
        let mods = Modifiers { ctrl: true, ..Default::default() };
        let toggle = FrameInput {
            keys: alloc::vec![KeyEvent { key: Key::Char('m'), down: true, mods }],
            mods,
            ..Default::default()
        };
        state.keyboard(&toggle, &mut clipboard);
        state.keyboard(&FrameInput { text: "sin(30)+sqrt(9)=".into(), ..Default::default() }, &mut clipboard);
        state.activate("Копия", &mut clipboard);
        assert_eq!(clipboard.text(), "3.5");
        state.keyboard(&toggle, &mut clipboard);
        assert_eq!(state.display_in(Language::English), ("", false));
        state.activate("C", &mut clipboard);
        state.activate("cos(", &mut clipboard);
        state.recall(true);
        assert_eq!(state.mode(), Mode::Degrees);
        assert_eq!(state.display_in(Language::English), ("3.5", false));
        state.recall(false);
        assert_eq!(state.mode(), Mode::Radians);
        assert_eq!(state.expression(), "cos(");
    }

    #[test]
    fn service_aliases_match_keypad_actions() {
        let mut state = State::default();
        let mut clip = Clipboard::default();
        state.activate("1", &mut clip);
        state.activate("BS", &mut clip);
        assert_eq!(state.expression(), "");
        state.activate("Копировать", &mut clip);
        assert_eq!(clip.text(), "");
    }
}
