//! Console-package smoke for registered window controls. It does not open a window.

use calculator::{
    controls::{Effect, Input, InputError, route},
    session::{Display, Session},
};

/// Prove that the semantic adapter keeps exact copied bytes and restores a draft.
pub(super) fn check() -> bool {
    let mut state = Session::default();
    let edit = route(&mut state, Input::Text(b"0,1"));
    let paste = route(&mut state, Input::Paste(b" + 0.123456789012345678901234 "));
    let submit = route(&mut state, Input::Control("calculator.submit"));
    let Ok(Effect::Copy(owned)) = route(&mut state, Input::Control("calculator.copy")) else {
        return false;
    };
    if [edit, paste, submit] != [Ok(Effect::None), Ok(Effect::None), Ok(Effect::None)]
        || state.display() != Display::Value("0.223456789012345678901234")
        || route(&mut state, Input::Control("system.run")) != Err(InputError::UnknownControl)
    {
        return false;
    }

    let clear = route(&mut state, Input::Control("calculator.clear"));
    let draft = route(&mut state, Input::Text(b"8+"));
    let older = route(&mut state, Input::Control("calculator.history.older"));
    if [clear, draft, older] != [Ok(Effect::None), Ok(Effect::None), Ok(Effect::None)]
        || state.display() != Display::Value("0.223456789012345678901234")
    {
        return false;
    }
    route(&mut state, Input::Control("calculator.history.newer")) == Ok(Effect::None)
        && state.expression() == "8+"
        && state.display() == Display::Empty
        && owned.as_bytes() == b"0.223456789012345678901234"
}
