use super::{EXPRESSION_CAPACITY, EditError, Editor};
use crate::CalcError;

#[test]
fn staged_entry_can_be_corrected_and_submitted_again() {
    let mut editor = Editor::new();
    editor.append("42 - 2 * 3 + ").unwrap();
    editor.append("5").unwrap();
    assert_eq!(editor.submit(), Ok(41));
    assert!(editor.backspace());
    assert_eq!(editor.result(), None);
    editor.append("4").unwrap();
    assert_eq!(editor.submit(), Ok(40));
    assert_eq!(editor.result(), Some(Ok(40)));
}

#[test]
fn invalid_edits_keep_the_expression_and_previous_result() {
    let mut editor = Editor::new();
    editor.append("20 / 2").unwrap();
    assert_eq!(editor.submit(), Ok(10));
    assert_eq!(editor.append("1×2"), Err(EditError::UnsupportedInput));
    assert_eq!(editor.expression(), "20 / 2");
    assert_eq!(editor.result(), Some(Ok(10)));
    assert_eq!(editor.append(""), Ok(()));
    assert_eq!(editor.result(), Some(Ok(10)));
}

#[test]
fn capacity_is_enforced_without_partial_writes() {
    let mut editor = Editor::new();
    let spaces = [b' '; EXPRESSION_CAPACITY - 1];
    editor
        .append(core::str::from_utf8(&spaces).unwrap())
        .unwrap();
    assert_eq!(editor.append("12"), Err(EditError::Full));
    assert_eq!(editor.expression().len(), EXPRESSION_CAPACITY - 1);
    assert_eq!(editor.append("1"), Ok(()));
    assert_eq!(editor.append("2"), Err(EditError::Full));
    assert_eq!(editor.submit(), Ok(1));
}

#[test]
fn arithmetic_error_keeps_input_and_clear_resets_both() {
    let mut editor = Editor::new();
    assert!(!editor.backspace());
    editor.append("7 / 0").unwrap();
    assert_eq!(editor.submit(), Err(CalcError::DivisionByZero));
    assert_eq!(editor.expression(), "7 / 0");
    assert_eq!(editor.result(), Some(Err(CalcError::DivisionByZero)));
    editor.clear();
    assert_eq!(editor.expression(), "");
    assert_eq!(editor.result(), None);
}

#[test]
fn scientific_mode_preserves_input_but_invalidates_answers_across_units() {
    use crate::Mode;
    let mut editor = Editor::new();
    assert_eq!(editor.append("sin(30)"), Err(EditError::UnsupportedInput));
    editor.set_mode(Mode::Degrees);
    editor.append("sin(30)").unwrap();
    let answer = editor.submit_value().unwrap();
    assert_eq!(editor.append("∫"), Err(EditError::UnsupportedInput));
    assert_eq!(editor.value(), Some(Ok(answer)));
    editor.set_mode(Mode::Radians);
    assert_eq!(editor.expression(), "sin(30)");
    assert_eq!(editor.value(), None);
    assert_ne!(editor.submit_value().unwrap(), answer);
    editor.clear();
    assert_eq!(editor.mode(), Mode::Radians);
    assert_eq!(editor.value(), None);
}
