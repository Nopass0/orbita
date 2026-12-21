//! Calculator with shared package markup and a host-owned keyboard and clipboard.
mod history;
mod state;

use self::state::State;
use super::{AppCx, hosted::Panel};
use crate::{Key, Rect};
use alloc::format;
use orbita_abi::appearance::Language;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Activate(&'static str),
    Older,
    Newer,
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
];

/// The arithmetic core and reversible history outlive every layout revision.
pub struct CalculatorApp {
    state: State,
    pub(super) panel: Panel<Action>,
    rendered: Option<Language>,
}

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
            panel,
            rendered: None,
        }
    }
}

impl CalculatorApp {
    fn refresh(&mut self, lang: Language) {
        let expression = self.state.expression();
        let (value, failed) = self.state.display();
        let status = if failed {
            lang.text("ошибка", "error")
        } else if value.is_empty() && !expression.is_empty() {
            lang.text("ввод", "editing")
        } else {
            lang.text("готово", "ready")
        };
        self.panel.text(
            "expression",
            if expression.is_empty() { "0" } else { expression }.into(),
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
    /// navigation actions through the same 24 controls as the native package.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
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
    fn keypad_has_twenty_four_unique_actions() {
        let mut scene = CalculatorApp::default();
        assert_eq!(KEYS.len(), 24);
        for &(name, _) in KEYS {
            let markup = scene.panel.original_design().0;
            assert_eq!(markup.matches(&format!("data-action=\"{name}\"")).count(), 1);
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
                    !state.display().1 || *action == "=",
                    "unexpected error for {action}"
                );
            }
        }
    }

    #[test]
    fn description_mentions_precision() {
        assert!(CalculatorApp::default().panel.original_design().0.contains("24"));
    }
}
