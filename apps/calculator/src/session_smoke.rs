//! Console-package smoke for the future window session. Does not create a window.

use calculator::session::{Action, Display, Outcome, Session};

/// Returns whether both exact copy formatting and history draft restoration work.
pub(super) fn check() -> bool {
    let mut session = Session::default();
    session.apply(Action::Text("0,1"));
    session.apply(Action::Paste(" + 0.123456789012345678901234 "));
    session.apply(Action::Submit);
    if session.display() != Display::Value("0.223456789012345678901234")
        || session.apply(Action::Copy) != Outcome::Copy("0.223456789012345678901234")
    {
        return false;
    }

    session.apply(Action::Clear);
    session.apply(Action::Text("8+"));
    session.apply(Action::Older);
    if session.apply(Action::Copy) != Outcome::Copy("0.223456789012345678901234") {
        return false;
    }
    session.apply(Action::Newer);
    session.expression() == "8+" && session.display() == Display::Empty
}
