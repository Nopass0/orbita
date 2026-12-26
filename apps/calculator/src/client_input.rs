//! Application-side replay check for a calculator view, not an SDK permission check.

use crate::{controls::{Effect, Input, InputError, route}, session::Session, view::View};

/// Layout of a view that has been acknowledged by the caller.
#[derive(Clone, Copy)]
struct Presented {
    revision: u64,
    generation: u64,
    width: u16,
    height: u16,
}

/// Consumes at most one accepted pointer action per presented view.
///
/// The future SDK must verify process, window and focus before handing the
/// event to this controller. The revision is local to one session and does
/// not authenticate anything. Model edits revoke outstanding frame input
/// automatically. Invalidate on focus loss or while resizing.
#[derive(Default)]
pub struct ClientInput {
    latest: u64,
    presented: Option<Presented>,
}

impl ClientInput {
    /// Make revision `revision` of a `width` × `height` client area eligible
    /// for pointer input. Revisions start at 1 and strictly increase. An
    /// invalid size revokes the previous view and consumes the revision;
    /// an old revision is ignored. Returns whether a plan was accepted.
    ///
    /// ```
    /// use calculator::{client_input::ClientInput, session::Session};
    /// let mut input = ClientInput::default();
    /// let state = Session::default();
    /// assert!(input.present(&state, 1, 176, 246));
    /// input.invalidate();
    /// assert!(!input.present(&state, 1, 176, 246));
    /// ```
    pub fn present(&mut self, session: &Session, revision: u64, width: u16, height: u16) -> bool {
        if revision <= self.latest {
            return false;
        }
        self.latest = revision;
        self.presented = session.presentation_generation()
            .and_then(|generation| View::new(session, width, height)
                .map(|_| Presented { revision, generation, width, height }));
        self.presented.is_some()
    }

    /// Clear the active view without allowing its revision to be reused.
    pub fn invalidate(&mut self) {
        self.presented = None;
    }

    /// Resolve a trusted client-space point `(x, y)` in a presented revision.
    /// A stale frame revision, changed model, disabled control or gap returns
    /// `Ok(None)` and leaves the session untouched. A hit consumes its revision before
    /// dispatch and returns the registered action's effect or error.
    pub fn activate(
        &mut self,
        session: &mut Session,
        revision: u64,
        x: u16,
        y: u16,
    ) -> Result<Option<Effect>, InputError> {
        let Some(frame) = self.presented.filter(|f| f.revision == revision) else {
            return Ok(None);
        };
        if session.presentation_generation() != Some(frame.generation) {
            self.invalidate();
            return Ok(None);
        }
        let Some(id) = View::new(session, frame.width, frame.height).and_then(|view| view.hit(x, y)) else {
            return Ok(None);
        };
        self.invalidate();
        route(session, Input::Control(id)).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(s: &Session, width: u16, id: &str) -> (u16, u16) {
        let view = View::new(s, width, 246).unwrap();
        let r = view.buttons().find(|b| b.id == id).unwrap().bounds;
        (r.x + r.width / 2, r.y + r.height / 2)
    }

    #[test]
    fn resize_rejects_old_point_even_if_it_would_hit_in_new_layout() {
        let mut session = Session::default();
        let mut input = ClientInput::default();
        assert!(input.present(&session, 1, 176, 246));
        let (x, y) = point(&session, 336, "calculator.digit.3");
        assert!(input.present(&session, 2, 336, 246));
        assert_eq!(input.activate(&mut session, 1, x, y), Ok(None));
        assert_eq!(session.expression(), "");
        assert_eq!(input.activate(&mut session, 2, x, y), Ok(Some(Effect::None)));
        assert_eq!(input.activate(&mut session, 2, x, y), Ok(None));
        assert_eq!(session.expression(), "3");
    }

    #[test]
    fn invalid_view_and_focus_loss_cannot_revive_stale_revision() {
        let mut session = Session::default();
        let mut input = ClientInput::default();
        assert!(!input.present(&session, 0, 176, 246));
        assert!(input.present(&session, 1, 176, 246));
        let (x, y) = point(&session, 176, "calculator.digit.3");
        assert!(!input.present(&session, 2, 176, 20));
        assert_eq!(input.activate(&mut session, 1, x, y), Ok(None));
        assert!(!input.present(&session, 2, 176, 246));
        assert!(input.present(&session, 3, 176, 246));
        input.invalidate();
        assert!(!input.present(&session, 3, 176, 246));
        assert_eq!(input.activate(&mut session, 3, x, y), Ok(None));
        assert_eq!(session.expression(), "");
    }

    #[test]
    fn external_edit_cannot_activate_a_control_from_the_old_view() {
        let mut session = Session::default();
        let mut input = ClientInput::default();
        let (x, y) = point(&session, 176, "calculator.copy");
        assert!(input.present(&session, 1, 176, 246));
        assert_eq!(session.apply(crate::session::Action::Text("7")), crate::session::Outcome::None);
        assert_eq!(input.activate(&mut session, 1, x, y), Ok(None));
        assert_eq!(session.expression(), "7");
        assert!(input.present(&session, 2, 176, 246));
        let Ok(Some(Effect::Copy(bytes))) = input.activate(&mut session, 2, x, y) else {
            panic!("copy on the updated frame should succeed");
        };
        assert_eq!(bytes.as_bytes(), b"7");
    }

    #[test]
    fn disabled_buttons_and_gaps_do_not_consume_the_frame() {
        let mut session = Session::default();
        let mut input = ClientInput::default();
        assert!(input.present(&session, 1, 176, 246));
        let (x, y) = point(&session, 176, "calculator.copy");
        assert_eq!(input.activate(&mut session, 1, x, y), Ok(None));
        assert_eq!(input.activate(&mut session, 1, 0, 0), Ok(None));
        let (x, y) = point(&session, 176, "calculator.digit.0");
        assert_eq!(input.activate(&mut session, 1, x, y), Ok(Some(Effect::None)));
        assert_eq!(session.expression(), "0");
    }
}
