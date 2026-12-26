use super::*;
use alloc::{format, string::ToString};
use orbita_calc::editor::EXPRESSION_CAPACITY;

#[test]
fn mixed_decimal_input_and_copy_are_exact() {
    let mut s = Session::default();
    for text in ["0", ",", "1"] {
        s.apply(Action::Text(text));
    }
    s.apply(Action::Paste(" +.123456789012345678901234 "));
    s.apply(Action::Submit);
    assert_eq!(s.display(), Display::Value("0.223456789012345678901234"));
    assert_eq!(s.apply(Action::Copy), Outcome::Copy("0.223456789012345678901234"));
    s.apply(Action::Clear);
    s.apply(Action::Text("1/3"));
    s.apply(Action::Submit);
    assert_eq!(s.apply(Action::Copy), Outcome::Copy("0.333333333333333333333333"));
}

#[test]
fn rejected_pastes_keep_expression_and_previous_copy() {
    let mut s = Session::default();
    s.apply(Action::Text("2+3"));
    s.apply(Action::Submit);
    for text in ["1\n2", "3\t", "число", "=7"] {
        s.apply(Action::Paste(text));
        assert_eq!(s.display(), Display::InputError(EditError::UnsupportedInput));
        assert_eq!(s.expression(), "2+3");
        assert_eq!(s.apply(Action::Copy), Outcome::Copy("5"));
    }
    s.apply(Action::Paste(&" ".repeat(PASTE_LIMIT + 1)));
    assert_eq!(s.display(), Display::InputError(EditError::Full));
    assert_eq!(s.expression(), "2+3");
    s.apply(Action::Text(&"9".repeat(EXPRESSION_CAPACITY)));
    assert_eq!(s.display(), Display::InputError(EditError::Full));
    assert_eq!(s.expression(), "2+3");
    assert_eq!(s.apply(Action::Copy), Outcome::Copy("5"));
}

#[test]
fn typed_error_and_repair_do_not_add_a_failed_history_entry() {
    let mut s = Session::default();
    s.apply(Action::Text("7/0"));
    s.apply(Action::Submit);
    assert_eq!(s.display(), Display::CalculationError(CalcError::DivisionByZero));
    assert!(!s.has_older());
    s.apply(Action::Backspace);
    s.apply(Action::Text("2"));
    s.apply(Action::Submit);
    assert_eq!(s.display(), Display::Value("3.5"));
    assert!(s.has_older());
}

#[test]
fn history_keeps_sixteen_unique_adjacent_results_and_restores_draft() {
    let mut s = Session::default();
    for number in 0..20 {
        s.apply(Action::Clear);
        s.apply(Action::Text(&format!("{number}")));
        s.apply(Action::Submit);
        s.apply(Action::Submit);
    }
    s.apply(Action::Clear);
    s.apply(Action::Text("8+"));
    for number in (4..20).rev() {
        assert!(s.has_older());
        s.apply(Action::Older);
        assert_eq!(s.expression(), number.to_string());
    }
    s.apply(Action::Older);
    assert!(!s.has_older());
    assert_eq!(s.expression(), "4");
    for _ in 0..16 {
        assert!(s.has_newer());
        s.apply(Action::Newer);
    }
    assert_eq!(s.expression(), "8+");
    assert_eq!(s.display(), Display::Empty);
    assert!(!s.has_newer());
}

#[test]
fn rejecting_an_edit_preserves_history_selection_and_valid_edit_detaches() {
    let mut s = Session::default();
    s.apply(Action::Text("2"));
    s.apply(Action::Submit);
    s.apply(Action::Clear);
    s.apply(Action::Text("9+"));
    s.apply(Action::Older);
    s.apply(Action::Paste("\t"));
    assert!(s.has_newer());
    s.apply(Action::Newer);
    assert_eq!(s.expression(), "9+");
    s.apply(Action::Older);
    s.apply(Action::Text("+3"));
    assert!(!s.has_newer());
    assert_eq!(s.expression(), "2+3");
}
