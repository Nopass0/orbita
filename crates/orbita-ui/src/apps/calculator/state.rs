use alloc::{
    format,
    string::{String, ToString},
};
use core::fmt::Write;

use orbita_abi::appearance::Language;
use orbita_calc::{
    CalcError, Mode, Number,
    editor::{EditError, Editor},
};

use super::history::History;

use crate::{
    clipboard::Clipboard,
    input::{FrameInput, Key},
};

/// Keyboard and keypad share this adapter; the arithmetic core is UI-free.
#[derive(Default)]
pub(super) struct State {
    editor: Editor,
    history: History,
    value: String,
    edit_error: Option<EditError>,
    operation_error: Option<CalcError>,
    memory: Option<Number>,
    // Changing units invalidates the old answer, while retaining the visible
    // expression for re-evaluation by Enter. New input still starts a draft.
    fresh: bool,
}

impl State {
    pub(super) fn mode(&self) -> Mode {
        self.editor.mode()
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode() {
            self.operation_error = None;
            self.fresh |= self.editor.value().is_some();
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
    /// to apply error styling. A result remains visible while the mode selector
    /// changes, until the user starts a new edit or submits the expression again.
    pub(super) fn display_in(&self, lang: Language) -> (&str, bool) {
        if let Some(err) = self.edit_error {
            return (
                match err {
                    EditError::Full => {
                        lang.text("Выражение слишком длинное", "Expression too long")
                    }
                    EditError::UnsupportedInput => {
                        lang.text("Недопустимый символ", "Invalid character")
                    }
                },
                true,
            );
        }
        match self
            .operation_error
            .map(Err)
            .or_else(|| self.editor.value())
        {
            Some(Ok(_)) => (&self.value, false),
            Some(Err(err)) => (
                match err {
                    CalcError::ExpectedNumber => lang.text("Ожидается число", "Expected a number"),
                    CalcError::UnexpectedToken => lang.text("Лишний символ", "Unexpected token"),
                    CalcError::UnclosedGroup => {
                        lang.text("Не закрыта скобка", "Missing closing parenthesis")
                    }
                    CalcError::GroupDepth => {
                        lang.text("Слишком много скобок", "Too many nested operations")
                    }
                    CalcError::DivisionByZero => lang.text("Деление на ноль", "Division by zero"),
                    CalcError::Domain => lang.text("Вне области определения", "Domain error"),
                    CalcError::Overflow => lang.text("Переполнение", "Overflow"),
                },
                true,
            ),
            // `Editor::set_mode` intentionally drops the typed value because
            // angle units may change its meaning. The UI still keeps the last
            // answer visible while `fresh` is set, so changing the selector
            // does not unexpectedly replace a readable result with the draft.
            None if self.fresh && !self.value.is_empty() => (&self.value, false),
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

    pub(super) fn entry(&self, position: usize) -> Option<(&Editor, &str)> {
        self.history.entry(position)
    }

    pub(super) fn select(&mut self, position: usize) {
        let next = self.history.select(position, &self.editor);
        self.restore(next);
    }

    pub(super) fn clear_history(&mut self) {
        self.history = History::default();
    }

    /// Moves one history slot in the direction given by `older: bool`.
    /// Returns `()`; when no slot exists, the editor and display are unchanged.
    pub(super) fn recall(&mut self, older: bool) {
        let next = if older {
            self.history.older(&self.editor)
        } else {
            self.history.newer()
        };
        self.restore(next);
    }

    fn restore(&mut self, next: Option<Editor>) {
        if let Some(editor) = next {
            self.operation_error = None;
            self.fresh = false;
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
        self.operation_error = None;
        if !input.is_empty() && self.fresh && !input.starts_with(['+', '-', '*', '/', '^', '!']) {
            self.replace(input);
            return;
        }
        if !input.is_empty()
            && let Some(Ok(number)) = self.editor.value()
        {
            // Digits start afresh. Operators continue with the last *value*,
            // preserving precedence and the true unrounded binary64 value.
            if matches!(input.as_bytes()[0], b'+' | b'-' | b'*' | b'/' | b'^' | b'!') {
                let literal = literal(number);
                let next = if literal.starts_with('-') && input.starts_with(['^', '!']) {
                    format!("({literal}){input}")
                } else {
                    format!("{literal}{input}")
                };
                self.replace(&next);
            } else {
                self.replace(input);
            }
            return;
        }
        self.edit_error = self.editor.append(input).err();
        if self.edit_error.is_none() && !input.is_empty() {
            self.fresh = false;
            self.history.detach();
        }
    }

    fn replace(&mut self, expression: &str) -> bool {
        let mut editor = Editor::new();
        editor.set_mode(self.mode());
        self.operation_error = None;
        self.edit_error = editor.append(expression).err();
        if self.edit_error.is_some() {
            return false;
        }
        self.fresh = false;
        self.history.detach();
        self.editor = editor;
        true
    }

    pub(super) fn memory(&self) -> Option<Number> {
        self.memory
    }

    fn memory_key(&mut self, key: &str) {
        match key {
            "mc" => self.memory = None,
            "mr" => {
                if let Some(value) = self.memory {
                    let literal = literal(value);
                    let expression = self.expression();
                    let base = if self.fresh || self.editor.value().is_some() {
                        ""
                    } else {
                        &expression[..operand_start(expression)]
                    };
                    let next = format!("{base}{literal}");
                    if self.mode() == Mode::Decimal
                        && matches!(value, Number::Scientific(_))
                        && self.mode().evaluate(&literal).is_err()
                    {
                        self.operation_error = Some(CalcError::Overflow);
                        return;
                    }
                    self.replace(&next);
                }
            }
            _ => {
                let mode = self.mode();
                let value = self
                    .editor
                    .value()
                    .unwrap_or_else(|| mode.evaluate(self.expression()));
                let result = value.and_then(|v| {
                    if key == "ms" {
                        return Ok(v);
                    }
                    let lhs = self.memory.map(literal).unwrap_or_else(|| "0".into());
                    let rhs = literal(v);
                    let op = if key == "m+" { '+' } else { '-' };
                    mode.evaluate(&format!("({lhs}){op}({rhs})"))
                });
                match result {
                    Ok(n) => self.memory = Some(n),
                    Err(e) => self.operation_error = Some(e),
                }
            }
        }
    }

    // Replace a complete operand in one transaction, preserving a pending
    // addition or a surrounding function call. Empty input starts a call.
    fn unary(&mut self, key: &str) {
        if self.fresh && !matches!(key, "ce" | "sign" | "%") {
            self.replace(&format!("{key}("));
            return;
        }
        let solved = self.editor.value().and_then(Result::ok).map(literal);
        let expression = solved
            .as_deref()
            .unwrap_or_else(|| self.expression())
            .trim_end();
        let start = operand_start(expression);
        let (base, raw) = expression.split_at(start);
        let term = raw.trim();
        let mut solve = false;
        let next = match key {
            "ce" => base.into(),
            "sign" => {
                if let Some(unsigned) = term.strip_prefix('-') {
                    format!("{base}{unsigned}")
                } else {
                    format!("{base}-{}", term.trim_start_matches('+'))
                }
            }
            "%" if term.is_empty() => return,
            "%" => {
                solve = true;
                let relative_to = base
                    .trim_end()
                    .strip_suffix(['+', '-'])
                    .and_then(|left| self.mode().evaluate(left).ok());
                if let Some(n) = relative_to {
                    format!("{base}({}*({term})/100)", literal(n))
                } else {
                    format!("{base}({term}/100)")
                }
            }
            name if term.is_empty() => format!("{base}{name}("),
            name => {
                solve = start == 0;
                format!("{base}{name}({term})")
            }
        };
        if self.replace(&next)
            && solve
            && !next.is_empty()
            && next.bytes().filter(|b| *b == b'(').count()
                == next.bytes().filter(|b| *b == b')').count()
        {
            self.submit();
        }
    }

    fn submit(&mut self) {
        self.fresh = false;
        if let Ok(number) = self.editor.submit_value() {
            self.history.record(&self.editor);
            self.set_value(number);
        }
    }

    /// Applies one keypad action. `action: &str` is an internal button label;
    /// `clipboard: &mut Clipboard` is written only for the copy action.
    /// Returns `()`; rejected edits keep the expression and set a display error.
    /// Example: `"="` evaluates the expression without clearing it.
    pub(super) fn activate(&mut self, action: &str, clipboard: &mut Clipboard) {
        self.edit_error = None;
        self.operation_error = None;
        match action {
            "C" => {
                self.fresh = false;
                self.editor.clear();
                self.history.detach();
            }
            "⌫" | "BS" | "Backspace" => {
                if self.editor.backspace() {
                    self.fresh = false;
                    self.history.detach();
                }
            }
            "=" => self.submit(),
            "ms" | "mc" | "mr" | "m+" | "m-" => self.memory_key(action),
            "sign" | "ce" | "%" | "sqr" | "sqrt" | "inv" | "cube" | "cbrt" | "abs" | "sin"
            | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "asinh"
            | "acosh" | "atanh" | "ln" | "log" | "lb" | "ten" | "two" | "exp" | "floor"
            | "round" | "ceil" => self.unary(action),
            "Копия" | "Копировать" => {
                let copy = if matches!(self.editor.value(), Some(Ok(_))) {
                    self.value.as_str()
                } else {
                    self.editor.expression()
                };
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
        } else if input.ctrl('r') {
            self.activate("mr", clipboard);
        } else if input.ctrl('l') {
            self.activate("mc", clipboard);
        } else if input.ctrl('p') {
            self.activate("m+", clipboard);
        } else if input.ctrl('q') {
            self.activate("m-", clipboard);
        } else if input.ctrl('v') {
            self.append(clipboard.text().trim());
        } else if !input.mods.ctrl && !input.mods.alt && !input.mods.logo && !input.text.is_empty()
        {
            let input_text = input.text.trim_end_matches('=');
            if let Some(left) = input_text.strip_suffix('%') {
                self.append(left);
                if self.edit_error.is_none() {
                    self.activate("%", clipboard);
                }
            } else {
                self.append(input_text);
            }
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

fn literal(number: Number) -> String {
    match number {
        Number::Decimal(n) => n.to_string(),
        Number::Scientific(n) if n == 0. => "0".into(),
        Number::Scientific(n) if !(1e-8..1e15).contains(&n.abs()) => format!("{n:e}"),
        Number::Scientific(n) => n.to_string(),
    }
}

// Walk the last signed atom, including nested function calls and exponent
// notation. At a pending operator the new entry starts just after it.
fn operand_start(s: &str) -> usize {
    let mut depth = 0;
    let b = s.as_bytes();
    for (i, ch) in s.bytes().enumerate().rev() {
        match ch {
            b')' => depth += 1,
            b'(' if depth > 0 => depth -= 1,
            _ if depth != 0 => continue,
            b'(' | b'*' | b'/' | b'^' => return i + 1,
            b'+' | b'-' => {
                let left = s[..i].trim_end();
                let Some(prev) = left.bytes().next_back() else {
                    continue;
                };
                if matches!(prev, b'+' | b'-' | b'*' | b'/' | b'^' | b'(') {
                    continue;
                }
                if matches!(prev, b'e' | b'E')
                    && i > 1
                    && matches!(b[i - 2], b'0'..=b'9' | b'.' | b',')
                {
                    continue;
                }
                return i + 1;
            }
            _ => {}
        }
    }
    0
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
        let mods = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        state.keyboard(
            &FrameInput {
                keys: alloc::vec![KeyEvent {
                    key: Key::Char('v'),
                    down: true,
                    mods
                }],
                mods,
                ..Default::default()
            },
            &mut clipboard,
        );
        state.activate("=", &mut clipboard);
        assert_eq!(
            state.display_in(Language::Russian),
            ("0.223456789012345678901234", false)
        );
        state.activate("Копия", &mut clipboard);
        assert_eq!(clipboard.text(), "0.223456789012345678901234");
    }

    #[test]
    fn mixed_keypad_keyboard_clipboard_and_error_path() {
        let mut state = State::default();
        let mut clip = Clipboard::default();
        for k in ["-", "(", "3", "+"] {
            state.activate(k, &mut clip);
        }
        let mut input = FrameInput {
            text: "4)*2".into(),
            ..Default::default()
        };
        input.keys.push(KeyEvent {
            key: Key::Enter,
            down: true,
            mods: Modifiers::default(),
        });
        state.keyboard(&input, &mut clip);
        assert_eq!(state.display_in(Language::Russian), ("-14", false));
        state.activate("Копия", &mut clip);
        assert_eq!(clip.text(), "-14");
        state.activate("C", &mut clip);
        let mods = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let pasted = FrameInput {
            keys: alloc::vec![KeyEvent {
                key: Key::Char('v'),
                down: true,
                mods,
            }],
            mods,
            ..Default::default()
        };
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
        let mods = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let toggle = FrameInput {
            keys: alloc::vec![KeyEvent {
                key: Key::Char('m'),
                down: true,
                mods
            }],
            mods,
            ..Default::default()
        };
        state.keyboard(&toggle, &mut clipboard);
        state.keyboard(
            &FrameInput {
                text: "sin(30)+sqrt(9)=".into(),
                ..Default::default()
            },
            &mut clipboard,
        );
        state.activate("Копия", &mut clipboard);
        assert_eq!(clipboard.text(), "3.5");
        state.keyboard(&toggle, &mut clipboard);
        // Switching angle units changes how a new expression is evaluated,
        // but the last answer remains useful context until the next edit.
        assert_eq!(state.display_in(Language::English), ("3.5", false));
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
    fn history_select_recovers_the_draft_and_caches_the_exact_display() {
        let mut s = State::default();
        let mut c = Clipboard::default();
        for key in ["1/3", "=", "5", "=", "40+"] {
            s.activate(key, &mut c);
        }
        assert_eq!(s.entry(1).unwrap().1, "0.333333333333333333333333");
        assert!(s.entry(usize::MAX).is_none());
        s.select(1);
        assert_eq!(s.expression(), "1/3");
        s.select(0);
        s.recall(false);
        assert_eq!(s.expression(), "40+");
        s.clear_history();
        assert_eq!(s.history_len(), 0);
        assert_eq!(s.expression(), "40+");
    }

    #[test]
    fn memory_precision_errors_continuation_and_percent() {
        let mut s = State::default();
        let mut c = Clipboard::default();
        for (seq, answer) in [
            (&["2+3", "=", "*", "4", "="][..], "20"),
            (&["2", "=", "3", "="], "3"),
            (&["200+15", "%"], "230"),
            (&["200-15", "%"], "170"),
            (&["200*15", "%"], "30"),
            (&["7+33", "ce", "4", "sign", "="], "3"),
            (&["4+", "sqrt", "9", ")", "="], "7"),
            (&["7-", "9", "sqrt", "="], "4"),
            (
                &[
                    "0.123456789012345678901234",
                    "ms",
                    "C",
                    "1",
                    "m+",
                    "C",
                    "0.5",
                    "m-",
                    "mr",
                    "=",
                ],
                "0.623456789012345678901234",
            ),
            (&["1234+", "mr", "="], "1234.623456789012345678901234"),
            (&["1/0", "ms", "C", "mr", "="], "0.623456789012345678901234"),
        ] {
            s.activate("C", &mut c);
            for k in seq {
                s.activate(k, &mut c);
            }
            assert_eq!(s.display_in(Language::English), (answer, false), "{seq:?}");
        }
        s.activate("mc", &mut c);
        assert!(s.memory().is_none());
    }

    #[test]
    fn switch_after_answer_and_recalculate_same_expression_in_other_units() {
        let mut s = State::default();
        let mut c = Clipboard::default();
        for k in ["12.5/4", "="] {
            s.activate(k, &mut c);
        }
        s.set_mode(Mode::Degrees);
        s.keyboard(
            &FrameInput {
                text: "sin(30)+sqrt(9)=".into(),
                ..Default::default()
            },
            &mut c,
        );
        assert_eq!(s.expression(), "sin(30)+sqrt(9)");
        assert_eq!(s.display_in(Language::English), ("3.5", false));
        s.set_mode(Mode::Radians);
        s.activate("=", &mut c);
        assert_eq!(s.expression(), "sin(30)+sqrt(9)");
        assert_ne!(s.display_in(Language::English).0, "3.5");
        s.set_mode(Mode::Decimal);
        s.activate("sqrt", &mut c);
        assert_eq!(s.expression(), "sqrt(");
        s.activate("4)", &mut c);
        s.set_mode(Mode::Degrees);
        s.activate("+5", &mut c);
        assert_eq!(s.expression(), "sqrt(4)+5");
    }

    #[test]
    fn mode_switch_keeps_last_answer_visible_until_new_input() {
        let mut s = State::default();
        let mut c = Clipboard::default();
        for key in ["7", "+", "8", "="] {
            s.activate(key, &mut c);
        }
        assert_eq!(s.display_in(Language::English), ("15", false));
        assert_eq!(s.expression(), "7+8");

        s.set_mode(Mode::Degrees);
        assert_eq!(s.display_in(Language::English), ("15", false));
        assert_eq!(s.expression(), "7+8");

        // A digit starts a new calculation and clears the preserved answer.
        s.activate("2", &mut c);
        assert_eq!(s.display_in(Language::English), ("", false));
        assert_eq!(s.expression(), "2");
    }

    #[test]
    fn operand_aware_edits_respect_nested_groups_and_scientific_digits() {
        for (expr, end) in [
            ("2+3", "3"),
            ("2-(-1)", "(-1)"),
            ("e+3", "3"),
            ("2*1e-4", "1e-4"),
            ("2*-3", "-3"),
            ("sin(30)+cos(3*2)", "cos(3*2)"),
            ("2^(-4)", "(-4)"),
            ("2+", ""),
            ("2+sin(", ""),
            ("sqrt(-2)", "sqrt(-2)"),
        ] {
            assert_eq!(&expr[operand_start(expr)..], end);
        }
        let mut s = State::default();
        s.set_mode(Mode::Degrees);
        let mut c = Clipboard::default();
        for k in ["-2", "=", "^", "2", "="] {
            s.activate(k, &mut c);
        }
        assert_eq!(s.display_in(Language::English), ("4", false));
        s.activate("🙂", &mut c);
        assert!(s.display_in(Language::English).1);
        assert_eq!(s.expression(), "(-2)^2");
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
