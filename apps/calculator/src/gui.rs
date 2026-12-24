//! Native window adapter for the calculator's versioned design resources.
//!
//! This module only translates registered markup actions into calculator
//! controls and mirrors the session snapshot into named view labels. It never
//! parses or evaluates markup. Copy updates the desktop clipboard and
//! the original file used by command-line workflows.

use calculator::{
    CalcError, Mode,
    controls::{Effect, Input, route},
    editor::EditError,
    session::{Display, Session},
};
#[cfg(test)]
const LAYOUT: &str = include_str!("../ui/layout.html");
#[cfg(test)]
const STYLE: &str = include_str!("../ui/style.css");
use orbita_sdk::view::{Event, ViewError};

/// File written when the user presses the copy button.
const COPY_PATH: &str = "/home/calculator-copy.txt";

/// Registered action identifiers, in the order declared to the view.
const ACTIONS: [&str; 29] = [
    "calculator.mode",
    "calculator.fn1",
    "calculator.fn2",
    "calculator.fn3",
    "calculator.functions",
    "calculator.clear",
    "calculator.backspace",
    "calculator.group.open",
    "calculator.group.close",
    "calculator.digit.7",
    "calculator.digit.8",
    "calculator.digit.9",
    "calculator.divide",
    "calculator.digit.4",
    "calculator.digit.5",
    "calculator.digit.6",
    "calculator.multiply",
    "calculator.digit.1",
    "calculator.digit.2",
    "calculator.digit.3",
    "calculator.subtract",
    "calculator.digit.0",
    "calculator.decimal.comma",
    "calculator.decimal.point",
    "calculator.add",
    "calculator.history.older",
    "calculator.history.newer",
    "calculator.copy",
    "calculator.submit",
];

/// Text values pushed to the view's named labels.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Labels {
    expression: String,
    result: String,
    status: String,
    mode: &'static str,
    functions: [&'static str; 3],
    page: String,
}

/// One-shot feedback produced by the action that just ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feedback<'a> {
    /// Normal update derived from the session alone.
    None,
    /// Copy bytes were written; carries the decoded text for the status line.
    Copied(&'a str),
    /// Writing the copy file failed.
    CopyFailed,
    /// The control adapter rejected the action before it reached the session.
    Rejected,
}

/// Russian label for a calculation error.
fn error_message(error: CalcError) -> &'static str {
    match error {
        CalcError::ExpectedNumber => "Ожидается число",
        CalcError::UnexpectedToken => "Лишний символ",
        CalcError::UnclosedGroup => "Не закрыта скобка",
        CalcError::GroupDepth => "Слишком много скобок",
        CalcError::DivisionByZero => "Деление на ноль",
        CalcError::Domain => "Вне области определения",
        CalcError::Overflow => "Переполнение",
    }
}

/// Russian label for an input edit rejection.
fn input_error_message(error: EditError) -> &'static str {
    match error {
        EditError::Full => "Выражение слишком длинное",
        EditError::UnsupportedInput => "Неподдерживаемый символ",
    }
}

/// Returns the text for the expression label: the current expression or "0".
fn expression_text(session: &Session) -> String {
    let expression = session.expression();
    if expression.is_empty() {
        "0".to_string()
    } else {
        expression.to_string()
    }
}

/// Returns the result label text and whether it represents an error state.
fn result_text(session: &Session) -> (String, bool) {
    match session.display() {
        Display::Value(value) => (value.to_string(), false),
        Display::CalculationError(error) => (error_message(error).to_string(), true),
        Display::InputError(error) => (input_error_message(error).to_string(), true),
        Display::Empty => ("0".to_string(), false),
    }
}

/// Formats the history counter and a localized state word.
fn status_text(session: &Session, state: &str) -> String {
    format!(
        "История {}/{} · {}",
        session.history_len(),
        session.history_capacity(),
        state
    )
}

/// Computes every label from the session and the latest action feedback.
fn labels_for(session: &Session, feedback: Feedback<'_>) -> Labels {
    let expression = expression_text(session);
    let (result, is_error) = result_text(session);
    let status = match feedback {
        Feedback::Copied(text) => status_text(session, &format!("скопировано: {text}")),
        Feedback::CopyFailed => "Не удалось скопировать".to_string(),
        Feedback::Rejected => status_text(session, "ошибка"),
        Feedback::None => {
            let state = if is_error {
                "ошибка"
            } else if matches!(session.display(), Display::Empty) {
                if session.expression().is_empty() {
                    "готово"
                } else {
                    "ввод"
                }
            } else {
                "готово"
            };
            status_text(session, state)
        }
    };
    let (page, count) = session.function_page();
    Labels {
        mode: match session.mode() {
            Mode::Decimal => "Точно",
            Mode::Degrees => "DEG",
            Mode::Radians => "RAD",
        },
        page: format!("{page}/{count} ›"),
        functions: session.functions().map(|s| s.trim_end_matches('(')),
        expression,
        result,
        status,
    }
}

/// Labels published before the first user action.
fn initial_labels() -> Labels {
    labels_for(&Session::default(), Feedback::None)
}

/// Open the window or allow main to use its CLI fallback.
pub(super) fn run() -> Option<i32> {
    let mut session = Session::default();
    let result = orbita_sdk::window!("Калькулятор")
        .fixed_size()
        .actions(&ACTIONS)
        .run(|event, ui| {
            let labels = match event {
                Event::Mount => initial_labels(),
                Event::Action(action) => match route(&mut session, Input::Control(action)) {
                    Ok(Effect::None) => labels_for(&session, Feedback::None),
                    Ok(Effect::Copy(payload)) => {
                        let text = String::from_utf8_lossy(payload.as_bytes());
                        let copied = orbita_sdk::view::copy_text(&text);
                        let feedback = match std::fs::write(COPY_PATH, payload.as_bytes()) {
                            _ if copied => Feedback::Copied(&text),
                            Ok(()) => return ui.text("status", "Сохранено в /home/calculator-copy.txt"),
                            Err(_) => Feedback::CopyFailed,
                        };
                        labels_for(&session, feedback)
                    }
                    Err(_) => labels_for(&session, Feedback::Rejected),
                },
                Event::Timer => return,
            };
            ui.text("expression", labels.expression);
            ui.text("result", labels.result);
            ui.text("status", labels.status);
            ui.text("mode", labels.mode);
            ui.text("functions", labels.page);
            for (key, label) in ["fn1", "fn2", "fn3"].into_iter().zip(labels.functions) {
                ui.text(key, label);
            }
        });
    match result {
        Ok(()) => Some(0),
        Err(ViewError::Unavailable) => None,
        Err(_) => Some(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calculator::session::{Action, Outcome};

    #[test]
    fn markup_and_registered_actions_agree_with_native_view_limits() {
        assert!(LAYOUT.len() <= 8192 && STYLE.len() <= 8192);
        assert_eq!(ACTIONS.len() + 3, 32);
        assert_eq!(LAYOUT.matches("<button ").count(), ACTIONS.len());
        let mut names = std::collections::BTreeSet::new();
        for action in ACTIONS {
            assert!(LAYOUT.contains(&format!("data-action=\"{action}\"")));
            assert!(route(&mut Session::default(), Input::Control(action)).is_ok());
            assert!(names.insert(action), "duplicate action {action}");
            assert!(action.starts_with("calculator."), "unexpected prefix {action}");
        }
    }

    #[test]
    fn initial_labels_show_zeroes_and_ready_history() {
        let labels = initial_labels();
        assert_eq!(labels.expression, "0");
        assert_eq!(labels.result, "0");
        assert_eq!(labels.status, "История 0/16 · готово");
    }

    #[test]
    fn expression_falls_back_to_zero_only_when_empty() {
        let mut session = Session::default();
        assert_eq!(expression_text(&session), "0");
        session.apply(Action::Text("12+"));
        assert_eq!(expression_text(&session), "12+");
        session.apply(Action::Clear);
        assert_eq!(expression_text(&session), "0");
    }

    #[test]
    fn typing_marks_input_state() {
        let mut session = Session::default();
        session.apply(Action::Text("7"));
        let labels = labels_for(&session, Feedback::None);
        assert_eq!(labels.expression, "7");
        assert_eq!(labels.result, "0");
        assert_eq!(labels.status, "История 0/16 · ввод");
    }

    #[test]
    fn submitted_value_shows_result_and_records_history() {
        let mut session = Session::default();
        session.apply(Action::Paste("0,1 + 0.2"));
        session.apply(Action::Submit);
        let labels = labels_for(&session, Feedback::None);
        assert_eq!(labels.expression, "0,1 + 0.2");
        assert_eq!(labels.result, "0.3");
        assert_eq!(labels.status, "История 1/16 · готово");
    }

    #[test]
    fn calculation_errors_are_localized_and_marked_error() {
        for (expression, expected) in [
            ("7/0", "Деление на ноль"),
            ("1+", "Ожидается число"),
            ("1 2", "Лишний символ"),
            ("(1+2", "Не закрыта скобка"),
        ] {
            let mut session = Session::default();
            session.apply(Action::Text(expression));
            session.apply(Action::Submit);
            let (text, is_error) = result_text(&session);
            assert_eq!(text, expected, "expression {expression}");
            assert!(is_error, "expression {expression}");
            assert_eq!(
                labels_for(&session, Feedback::None).status,
                format!("История 0/{} · ошибка", session.history_capacity())
            );
        }
    }

    #[test]
    fn all_calculation_error_variants_have_labels() {
        let cases = [
            (CalcError::ExpectedNumber, "Ожидается число"),
            (CalcError::UnexpectedToken, "Лишний символ"),
            (CalcError::UnclosedGroup, "Не закрыта скобка"),
            (CalcError::GroupDepth, "Слишком много скобок"),
            (CalcError::DivisionByZero, "Деление на ноль"),
            (CalcError::Domain, "Вне области определения"),
            (CalcError::Overflow, "Переполнение"),
        ];
        for (error, expected) in cases {
            assert_eq!(error_message(error), expected);
        }
    }

    #[test]
    fn input_errors_are_localized_and_marked_error() {
        let mut full = Session::default();
        let long = "1".repeat(200);
        full.apply(Action::Text(&long));
        assert_eq!(
            result_text(&full),
            ("Выражение слишком длинное".to_string(), true)
        );

        let mut unsupported = Session::default();
        unsupported.apply(Action::Text("1"));
        unsupported.apply(Action::Text("\u{1}"));
        assert_eq!(
            result_text(&unsupported),
            ("Неподдерживаемый символ".to_string(), true)
        );
    }

    #[test]
    fn status_text_formats_counter_and_state() {
        let mut session = Session::default();
        assert_eq!(status_text(&session, "готово"), "История 0/16 · готово");
        session.apply(Action::Text("1+1"));
        session.apply(Action::Submit);
        assert_eq!(status_text(&session, "готово"), "История 1/16 · готово");
    }

    #[test]
    fn copy_feedback_reports_success_and_failure_without_panicking() {
        let mut session = Session::default();
        session.apply(Action::Text("7"));
        let copied = labels_for(&session, Feedback::Copied("7"));
        assert_eq!(
            copied.status,
            format!("История 0/{} · скопировано: 7", session.history_capacity())
        );
        let failed = labels_for(&session, Feedback::CopyFailed);
        assert_eq!(failed.status, "Не удалось скопировать");
        let rejected = labels_for(&session, Feedback::Rejected);
        assert_eq!(
            rejected.status,
            format!("История 0/{} · ошибка", session.history_capacity())
        );
    }

    #[test]
    fn copy_action_uses_session_payload() {
        let mut session = Session::default();
        session.apply(Action::Text("3*4"));
        session.apply(Action::Submit);
        let value = match session.apply(Action::Copy) {
            Outcome::Copy(value) => value.to_string(),
            Outcome::None => panic!("copy payload expected"),
        };
        assert_eq!(value, "12");
        assert_eq!(
            labels_for(&session, Feedback::Copied(&value)).status,
            format!("История 1/{} · скопировано: 12", session.history_capacity())
        );
    }
}
