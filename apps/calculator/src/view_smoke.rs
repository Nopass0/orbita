//! Ring-3 console fixture: evaluate through client coordinates, not a live window.

use calculator::{
    controls::{Effect, Input, route},
    session::{Display, Session},
    view::View,
};

/// Resolve the center of a registered, enabled fixture key and dispatch it.
fn press(state: &mut Session, width: u16, id: &str) -> Option<Effect> {
    let view = View::new(state, width, 246)?;
    let key = view.buttons().find(|key| key.id == id)?;
    let r = key.bounds;
    let registered = view.hit(r.x + r.width / 2, r.y + r.height / 2)?;
    route(state, Input::Control(registered)).ok()
}

/// Check compact and wide plans against one real app session and exact copy.
pub(super) fn check() -> bool {
    let mut state = Session::default();
    let layout = |width, session: &Session| {
        let view = View::new(session, width, 246).unwrap();
        let first = view.buttons().next().unwrap();
        view.buttons().filter(|b| b.bounds.y == first.bounds.y).count()
    };
    if layout(176, &state) != 4 || layout(336, &state) != 8
        || press(&mut state, 176, "calculator.copy").is_some()
    {
        return false;
    }
    for (width, id) in [
        (176, "calculator.digit.0"), (176, "calculator.decimal.comma"),
        (176, "calculator.digit.1"), (336, "calculator.add"),
        (336, "calculator.digit.0"), (336, "calculator.decimal.point"),
        (336, "calculator.digit.2"), (336, "calculator.submit"),
    ] {
        if press(&mut state, width, id) != Some(Effect::None) { return false; }
    }
    for width in [176, 336] {
        let view = View::new(&state, width, 246).unwrap();
        if view.expression().1 != "0,1+0.2" || view.result().1 != Display::Value("0.3") {
            return false;
        }
    }
    let Some(Effect::Copy(payload)) = press(&mut state, 176, "calculator.copy") else {
        return false;
    };
    payload.as_bytes() == b"0.3"
}
