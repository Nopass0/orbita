use alloc::string::String;
use core::fmt::Write;

use orbita_calc::{CalcError, editor::{EditError, Editor}};

use crate::{clipboard::Clipboard, input::{FrameInput, Key}};

/// Keyboard and keypad share this adapter; the arithmetic core is UI-free.
#[derive(Default)]
pub(super) struct State {
    editor: Editor,
    value: String,
    edit_error: Option<EditError>,
}

impl State {
    /// Returns the current bounded, ASCII expression as a borrowed `&str`.
    pub(super) fn expression(&self) -> &str {
        self.editor.expression()
    }

    /// Returns `(&str, bool)`: cached result or localized error, and whether
    /// to apply error styling. A new expression without a result uses an empty string.
    pub(super) fn display(&self) -> (&str, bool) {
        if let Some(err) = self.edit_error {
            return (match err {
                EditError::Full => "Выражение слишком длинное",
                EditError::UnsupportedInput => "Недопустимый символ",
            }, true);
        }
        match self.editor.result() {
            Some(Ok(_)) => (&self.value, false),
            Some(Err(err)) => (match err {
                CalcError::ExpectedNumber => "Ожидается число",
                CalcError::UnexpectedToken => "Лишний символ",
                CalcError::UnclosedGroup => "Не закрыта скобка",
                CalcError::GroupDepth => "Слишком много скобок",
                CalcError::DivisionByZero => "Деление на ноль",
                CalcError::Overflow => "Переполнение",
            }, true),
            None => ("", false),
        }
    }

    /// Applies one keypad action. `action: &str` is an internal button label;
    /// `clipboard: &mut Clipboard` is written only for the copy action.
    /// Returns `()`; rejected edits keep the expression and set a display error.
    /// Example: `"="` evaluates the expression without clearing it.
    pub(super) fn activate(&mut self, action: &str, clipboard: &mut Clipboard) {
        self.edit_error = None;
        match action {
            "C" => self.editor.clear(),
            "⌫" => { self.editor.backspace(); }
            "=" => {
                if let Ok(number) = self.editor.submit() {
                    self.value.clear();
                    let _ = write!(self.value, "{number}");
                }
            }
            "Копия" => {
                let copy = if matches!(self.editor.result(), Some(Ok(_))) {
                    self.value.as_str()
                } else { self.editor.expression() };
                let _ = clipboard.set_text(copy);
            }
            _ => self.edit_error = self.editor.append(action).err(),
        }
    }

    /// Processes `input: &FrameInput` from the focused window, reading or
    /// updating `clipboard: &mut Clipboard` only on the matching shortcut.
    /// Returns `()`; text is handled before Enter to preserve same-frame input.
    /// Example: Ctrl+V appends one validated clipboard edit without clearing input.
    pub(super) fn keyboard(&mut self, input: &FrameInput, clipboard: &mut Clipboard) {
        if input.ctrl('v') {
            self.edit_error = self.editor.append(clipboard.text().trim()).err();
        } else if !input.mods.ctrl && !input.mods.alt && !input.mods.logo && !input.text.is_empty() {
            self.edit_error = self.editor.append(input.text.trim_end_matches('=')).err();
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
    fn mixed_keypad_keyboard_clipboard_and_error_path() {
        let mut state = State::default();
        let mut clip = Clipboard::default();
        for k in ["-", "(", "3", "+"] { state.activate(k, &mut clip); }
        let mut input = FrameInput { text: "4)*2".into(), ..Default::default() };
        input.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
        state.keyboard(&input, &mut clip);
        assert_eq!(state.display(), ("-14", false));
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
        assert!(state.display().1);
    }
}
