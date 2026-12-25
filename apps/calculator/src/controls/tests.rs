use super::*;
use crate::session::Display;

#[test]
fn named_keys_and_text_calculate_without_evaluating_names() {
    let mut state = Session::default();
    for id in ["calculator.digit.0", "calculator.decimal.comma", "calculator.digit.1", "calculator.add"] {
        assert_eq!(route(&mut state, Input::Control(id)), Ok(Effect::None));
    }
    route(&mut state, Input::Text(b"0.2")).unwrap();
    route(&mut state, Input::Control("calculator.submit")).unwrap();
    assert_eq!(state.display(), Display::Value("0.3"));
    for bad in ["calculator.digit.00", "calculator.digit.１", "calculator.clear ", "terminal.clear", "calculator.exec"] {
        assert_eq!(route(&mut state, Input::Control(bad)), Err(InputError::UnknownControl));
    }
    assert_eq!(state.expression(), "0,1+0.2");
    assert_eq!(state.display(), Display::Value("0.3"));
}

#[test]
fn rejects_invalid_event_bytes_before_editing() {
    let mut state = Session::default();
    route(&mut state, Input::Text(b"123")).unwrap();
    for input in [Input::Text(&[0xff]), Input::Paste(&[0xf0, 0x9f])] {
        assert_eq!(route(&mut state, input), Err(InputError::InvalidText));
    }
    assert_eq!(route(&mut state, Input::Text(&[b'0'; EXPRESSION_CAPACITY + 1])), Err(InputError::TooLong));
    assert_eq!(route(&mut state, Input::Paste(&[b' '; EXPRESSION_CAPACITY * 2 + 1])), Err(InputError::TooLong));
    assert_eq!(state.expression(), "123");
    assert_eq!(state.display(), Display::Empty);
}

#[test]
fn owned_copy_survives_recall_replacement_and_clear() {
    let mut state = Session::default();
    route(&mut state, Input::Paste(b" 0,1+0.123456789012345678901234 ")).unwrap();
    route(&mut state, Input::Control("calculator.submit")).unwrap();
    let Ok(Effect::Copy(copy)) = route(&mut state, Input::Control("calculator.copy")) else {
        panic!("missing effect");
    };
    route(&mut state, Input::Control("calculator.clear")).unwrap();
    route(&mut state, Input::Text(b"8+")).unwrap();
    route(&mut state, Input::Control("calculator.history.older")).unwrap();
    assert_eq!(state.display(), Display::Value("0.223456789012345678901234"));
    route(&mut state, Input::Control("calculator.history.newer")).unwrap();
    assert_eq!(state.expression(), "8+");
    assert_eq!(copy.as_bytes(), b"0.223456789012345678901234");
}

#[test]
fn maximum_expression_can_be_copied_without_truncating() {
    let mut state = Session::default();
    let full = [b'1'; EXPRESSION_CAPACITY];
    route(&mut state, Input::Text(&full)).unwrap();
    let Ok(Effect::Copy(out)) = route(&mut state, Input::Control("calculator.copy")) else {
        panic!("missing full expression");
    };
    assert_eq!(out.as_bytes(), full);
}

#[test]
fn function_buttons_and_history_restore_units_and_answer() {
    use crate::Mode;
    let mut s = Session::default();
    for name in ["calculator.fn1", "calculator.digit.3", "calculator.digit.0", "calculator.group.close", "calculator.submit"] {
        route(&mut s, Input::Control(name)).unwrap();
    }
    assert_eq!(s.mode(), Mode::Degrees);
    assert_eq!(s.display(), Display::Value("0.5"));
    route(&mut s, Input::Control("calculator.mode")).unwrap();
    assert_eq!(s.display(), Display::Empty);
    route(&mut s, Input::Control("calculator.submit")).unwrap();
    assert_eq!(s.history_len(), 2);
    for _ in 0..2 {
        route(&mut s, Input::Control("calculator.history.older")).unwrap();
    }
    assert_eq!(s.mode(), Mode::Degrees);
    assert_eq!(s.display(), Display::Value("0.5"));
    route(&mut s, Input::Control("calculator.history.newer")).unwrap();
    assert_eq!(s.mode(), Mode::Radians);
    assert_ne!(s.display(), Display::Value("0.5"));
    for _ in 0..2 {
        route(&mut s, Input::Control("calculator.functions")).unwrap();
    }
    assert_eq!(s.functions(), ["sqrt(", "cbrt(", "^"]);
}

#[test]
fn full_expression_rejects_function_without_switching_to_floats() {
    let mut s = Session::default();
    route(&mut s, Input::Text(&[b'0'; EXPRESSION_CAPACITY])).unwrap();
    route(&mut s, Input::Control("calculator.submit")).unwrap();
    route(&mut s, Input::Control("calculator.fn1")).unwrap();
    assert_eq!(s.mode(), crate::Mode::Decimal);
    assert_eq!(s.display(), Display::InputError(crate::editor::EditError::Full));
    assert_eq!(s.apply(Action::Copy), Outcome::Copy("0"));
}
