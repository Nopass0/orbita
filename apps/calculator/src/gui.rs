//! Native window adapter for the calculator's versioned design resources.
//!
//! This module only translates registered markup actions into calculator
//! controls and mirrors the session snapshot into named view labels. It never
//! parses or evaluates markup, and copy requests are written as exact bytes
//! through the standard filesystem.

use calculator::{
    CalcError,
    controls::{Effect, Input, route},
    editor::EditError,
    session::{Display, Session},
};
use orbita_sdk::view::View;

const LAYOUT: &str = include_str!("../ui/layout.html");
const STYLE: &str = include_str!("../ui/style.css");

/// File written when the user presses the copy button.
const COPY_PATH: &str = "/home/calculator-copy.txt";

/// Registered action identifiers, in the order declared to the view.
const ACTIONS: [&str; 24] = [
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
    Labels {
        expression,
        result,
        status,
    }
}

/// Labels published before the first user action.
fn initial_labels() -> Labels {
    labels_for(&Session::default(), Feedback::None)
}

/// Pushes all dynamic labels to the view, ignoring rejected label ids.
fn publish(view: &View<'_>, labels: &Labels) {
    view.text("expression", &labels.expression);
    view.text("result", &labels.result);
    view.text("status", &labels.status);
}

/// Recomputes labels and updates the view after one action.
fn refresh(view: &View<'_>, session: &Session, feedback: Feedback<'_>) {
    publish(view, &labels_for(session, feedback));
}

/// Opens the calculator window and serves actions until it is closed.
///
/// Returns `None` when no window could be shown so `main` can keep its CLI
/// fallback, or `Some(0)` after the window closes.
pub(super) fn run() -> Option<i32> {
    let Some(view) = View::show("Калькулятор", LAYOUT, STYLE, &ACTIONS, &[]) else {
        return None;
    };
    let mut session = Session::default();
    publish(&view, &initial_labels());

    while let Some(action) = view.next_action() {
        match route(&mut session, Input::Control(action)) {
            Ok(Effect::None) => refresh(&view, &session, Feedback::None),
            Ok(Effect::Copy(payload)) => {
                let text = String::from_utf8_lossy(payload.as_bytes()).into_owned();
                let feedback = match std::fs::write(COPY_PATH, payload.as_bytes()) {
                    Ok(()) => Feedback::Copied(&text),
                    Err(_) => Feedback::CopyFailed,
                };
                refresh(&view, &session, feedback);
            }
            Err(_) => refresh(&view, &session, Feedback::Rejected),
        }
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calculator::session::{Action, Outcome};

    #[test]
    fn actions_are_exactly_twenty_four_unique_registered_names() {
        assert_eq!(ACTIONS.len(), 24);
        let mut names = std::collections::BTreeSet::new();
        for action in ACTIONS {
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
