//! Ring-3 console fixture: evaluate through client coordinates, not a live window.

use calculator::{
    client_input::ClientInput,
    controls::{Effect, Input, route},
    session::{Display, Session},
    view::View,
};

/// Resolve the center of a registered, enabled fixture key and dispatch it.
fn press(input: &mut ClientInput, state: &mut Session, revision: u64, width: u16, id: &str) -> Option<Effect> {
    if !input.present(state, revision, width, 246) {
        return None;
    }
    let view = View::new(state, width, 246)?;
    let key = view.buttons().find(|key| key.id == id)?;
    let r = key.bounds;
    input.activate(state, revision, r.x + r.width / 2, r.y + r.height / 2).ok()?
}

/// Check compact and wide plans against one real app session and exact copy.
pub(super) fn check() -> bool {
    let mut state = Session::default();
    let mut input = ClientInput::default();
    let layout = |width, session: &Session| {
        let view = View::new(session, width, 246).unwrap();
        let first = view.buttons().next().unwrap();
        view.buttons().filter(|b| b.bounds.y == first.bounds.y).count()
    };
    if layout(176, &state) != 4 || layout(336, &state) != 8
        || press(&mut input, &mut state, 1, 176, "calculator.copy").is_some()
    {
        return false;
    }
    for (i, (width, id)) in [
        (176, "calculator.digit.0"), (176, "calculator.decimal.comma"),
        (176, "calculator.digit.1"), (336, "calculator.add"),
        (336, "calculator.digit.0"), (336, "calculator.decimal.point"),
        (336, "calculator.digit.2"), (336, "calculator.submit"),
    ].into_iter().enumerate() {
        if press(&mut input, &mut state, i as u64 + 2, width, id) != Some(Effect::None) {
            return false;
        }
    }
    for width in [176, 336] {
        let view = View::new(&state, width, 246).unwrap();
        if view.expression().1 != "0,1+0.2" || view.result().1 != Display::Value("0.3") {
            return false;
        }
    }
    // This coordinate hits Copy in the wide plan, but a queued event
    // from the previous compact plan must never copy the current result.
    let wide = View::new(&state, 336, 246).unwrap();
    let copy = wide.buttons().find(|b| b.id == "calculator.copy").unwrap().bounds;
    if !input.present(&state, 19, 176, 246)
        || !input.present(&state, 20, 336, 246)
        || input.activate(&mut state, 19, copy.x, copy.y) != Ok(None)
    {
        return false;
    }
    input.invalidate();
    if input.activate(&mut state, 20, copy.x, copy.y) != Ok(None) {
        return false;
    }
    let Some(Effect::Copy(payload)) = press(&mut input, &mut state, 21, 176, "calculator.copy") else {
        return false;
    };
    if payload.as_bytes() != b"0.3" || !input.present(&state, 22, 336, 246) {
        return false;
    }
    if route(&mut state, Input::Control("calculator.clear")) != Ok(Effect::None)
        || route(&mut state, Input::Text(b"7")) != Ok(Effect::None)
        || input.activate(&mut state, 22, copy.x, copy.y) != Ok(None)
    {
        return false;
    }
    let Some(Effect::Copy(payload)) = press(&mut input, &mut state, 23, 336, "calculator.copy") else {
        return false;
    };
    if payload.as_bytes() != b"7" {
        return false;
    }
    println!("calculator view smoke: stale model frame rejected before copy");
    true
}
