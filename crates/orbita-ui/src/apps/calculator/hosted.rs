//! The SDK panel and the integrated adaptive keyboard share one editor,
//! scientific mode, history and clipboard. The panel owns only its markup.
use super::{AppCx, CalculatorApp, Key, Language, Mode, Panel, Rect, State};
use alloc::format;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Activate(&'static str),
    Older,
    Newer,
    Mode,
    Page,
    Function(usize),
}

const KEYS: &[(&str, Action)] = &[
    ("calculator.clear", Action::Activate("C")),
    ("calculator.backspace", Action::Activate("⌫")),
    ("calculator.group.open", Action::Activate("(")),
    ("calculator.group.close", Action::Activate(")")),
    ("calculator.digit.7", Action::Activate("7")),
    ("calculator.digit.8", Action::Activate("8")),
    ("calculator.digit.9", Action::Activate("9")),
    ("calculator.divide", Action::Activate("/")),
    ("calculator.digit.4", Action::Activate("4")),
    ("calculator.digit.5", Action::Activate("5")),
    ("calculator.digit.6", Action::Activate("6")),
    ("calculator.multiply", Action::Activate("*")),
    ("calculator.digit.1", Action::Activate("1")),
    ("calculator.digit.2", Action::Activate("2")),
    ("calculator.digit.3", Action::Activate("3")),
    ("calculator.subtract", Action::Activate("-")),
    ("calculator.digit.0", Action::Activate("0")),
    ("calculator.decimal.comma", Action::Activate(",")),
    ("calculator.decimal.point", Action::Activate(".")),
    ("calculator.add", Action::Activate("+")),
    ("calculator.history.older", Action::Older),
    ("calculator.history.newer", Action::Newer),
    ("calculator.copy", Action::Activate("Копия")),
    ("calculator.submit", Action::Activate("=")),
    ("calculator.mode", Action::Mode),
    ("calculator.fn1", Action::Function(0)),
    ("calculator.fn2", Action::Function(1)),
    ("calculator.fn3", Action::Function(2)),
    ("calculator.functions", Action::Page),
];

const FUNCTIONS: [[&str; 3]; 6] = [
    ["sin(", "cos(", "tan("],
    ["asin(", "acos(", "atan("],
    ["sqrt(", "cbrt(", "^"],
    ["ln(", "log(", "exp("],
    ["pi", "e", "!"],
    ["abs(", "^2", "^(-1)"],
];

impl Default for CalculatorApp {
    fn default() -> Self {
        let panel = Panel::mount(
            include_str!("../../../../../apps/calculator/ui/layout.html"),
            include_str!("../../../../../apps/calculator/ui/style.css"),
            KEYS,
            &[],
            false,
        )
        .expect("invalid bundled calculator");
        Self {
            state: State::default(),
            hosted: false,
            function_page: 0,
            second: false,
            hyperbolic: false,
            radians: false,
            history: None,
            offset: 0.,
            last_display: Default::default(),
            last_failed: false,
            copied_until: 0.,
            panel,
            rendered: None,
        }
    }
}

impl CalculatorApp {
    pub(in crate::apps) fn hosted() -> Self {
        Self {
            hosted: true,
            ..Self::default()
        }
    }

    pub(in crate::apps) fn is_hosted(&self) -> bool {
        self.hosted
    }

    fn refresh(&mut self, lang: Language) {
        let mode = match self.state.mode() {
            Mode::Decimal => lang.text("Точно 24", "Exact 24"),
            Mode::Degrees => "DEG",
            Mode::Radians => "RAD",
        };
        self.panel.text("mode", mode.into());
        self.panel.text(
            "functions",
            format!("{}/{} ›", self.function_page + 1, FUNCTIONS.len()),
        );
        for (id, token) in ["fn1", "fn2", "fn3"]
            .into_iter()
            .zip(FUNCTIONS[self.function_page])
        {
            self.panel.text(id, token.trim_end_matches('(').into());
        }
        let expression = self.state.expression();
        let (value, failed) = self.state.display_in(lang);
        let status = if failed {
            lang.text("ошибка", "error")
        } else if value.is_empty() && !expression.is_empty() {
            lang.text("ввод", "editing")
        } else {
            lang.text("готово", "ready")
        };
        self.panel.text(
            "expression",
            if expression.is_empty() {
                "0"
            } else {
                expression
            }
            .into(),
        );
        self.panel
            .text("result", if value.is_empty() { "0" } else { value }.into());
        self.panel.text(
            "status",
            format!(
                "{} {}/{} · {status}",
                lang.text("История", "History"),
                self.state.history_len(),
                self.state.history_capacity()
            ),
        );
        self.panel.enabled("key-older", self.state.has_older());
        self.panel.enabled("key-newer", self.state.has_newer());
        self.panel.enabled("key-copy", !expression.is_empty());
        self.rendered = Some(lang);
    }

    /// Process a full keyboard edit atomically and dispatch pointer and
    /// navigation actions through the same 29 controls as the native package.
    pub(super) fn draw_hosted(&mut self, cx: &mut AppCx, body: Rect) {
        let input = &cx.ui.input;
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            let editing = !input.text.is_empty()
                || input.ctrl('v')
                || input.ctrl('c')
                || [Key::Up, Key::Down, Key::Backspace, Key::Escape]
                    .iter()
                    .any(|k| input.pressed(*k));
            if editing && !matches!(input.text.as_str(), "c" | "y" | "[" | "]") {
                self.state.keyboard(input, &mut cx.ui.clipboard);
                cx.ui.keys_taken = true;
                self.rendered = None;
            }
        }
        if self.rendered != Some(cx.settings.language) {
            self.refresh(cx.settings.language);
        }
        self.panel.draw(cx, body);
        while let Some(action) = self.panel.take() {
            match action {
                Action::Mode => self.state.set_mode(self.state.mode().next()),
                Action::Page => self.function_page = (self.function_page + 1) % FUNCTIONS.len(),
                Action::Function(i) => {
                    if self.state.mode() == Mode::Decimal {
                        self.state.set_mode(Mode::Degrees);
                    }
                    self.state
                        .activate(FUNCTIONS[self.function_page][i], &mut cx.ui.clipboard);
                }
                Action::Older => self.state.recall(true),
                Action::Newer => self.state.recall(false),
                Action::Activate(key) => self.state.activate(key, &mut cx.ui.clipboard),
            }
            self.rendered = None;
            cx.ui.anims.mark_active();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Clipboard;

    #[test]
    fn keypad_has_twenty_nine_unique_actions() {
        let mut scene = CalculatorApp::hosted();
        assert_eq!(KEYS.len(), 29);
        for &(name, _) in KEYS {
            let markup = scene.panel.original_design().0;
            assert_eq!(
                markup.matches(&format!("data-action=\"{name}\"")).count(),
                1
            );
        }
        scene.refresh(Language::English);
        assert!(scene.panel.has_label("status"));
    }

    #[test]
    fn all_keypad_editor_actions_are_accepted_by_state() {
        let mut state = State::default();
        let mut clipboard = Clipboard::default();
        for (_, key) in KEYS {
            if let Action::Activate(action) = key {
                state.activate("C", &mut clipboard);
                state.activate(action, &mut clipboard);
                assert!(
                    !state.display_in(Language::English).1 || *action == "=",
                    "unexpected error for {action}"
                );
            }
        }
    }

    #[test]
    fn description_mentions_precision() {
        assert!(
            CalculatorApp::hosted()
                .panel
                .original_design()
                .0
                .contains("24")
        );
    }
}
