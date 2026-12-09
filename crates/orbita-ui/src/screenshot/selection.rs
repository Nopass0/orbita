//! Modal area-selection state shared by the software desktop and host fixtures.
//!
//! The consumer decides which physical shortcut requests activation and owns
//! the overlay, framebuffer, and any eventual save or clipboard action.

use crate::{geom::Vec2, input::MouseButtons};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    AwaitRelease,
    Ready,
    Dragging { start: Vec2, current: Vec2 },
    CancelledUntilRelease,
}

/// One frame's selection result. Pointer input is consumed for the entire
/// frame whenever this value is not [`SelectionEvent::PassThrough`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SelectionEvent {
    /// All input belongs to the ordinary desktop.
    PassThrough,
    /// Selection is active; continue to suppress desktop clicks.
    Selecting,
    /// Escape or pointer loss cancelled without providing a capture.
    Cancelled,
    /// The left button was released with both corners in logical pixels.
    Selected {
        /// Original position of the press.
        start: Vec2,
        /// Final position of the release.
        end: Vec2,
    },
}

/// Tracks one modal selection without drawing into the capture source.
///
/// ```
/// use orbita_ui::{geom::Vec2, input::MouseButtons, screenshot::{Selection, SelectionEvent}};
/// let mut selection = Selection::default();
/// assert_eq!(selection.update(true, false, None, MouseButtons(0)), SelectionEvent::Selecting);
/// let a = Vec2::new(4.0, 5.0);
/// let b = Vec2::new(10.0, 12.0);
/// selection.update(false, false, Some(a), MouseButtons(MouseButtons::LEFT));
/// assert_eq!(selection.update(false, false, Some(b), MouseButtons(0)),
///            SelectionEvent::Selected { start: a, end: b });
/// ```
#[derive(Default)]
pub struct Selection {
    phase: Phase,
    shortcut_down: bool,
}

impl Selection {
    /// Process the sampled shortcut, Escape and pointer state for this frame.
    ///
    /// `shortcut_down` is a level, not a repeat event. The desktop should map
    /// physical key transitions to this level and call this on every frame.
    /// Escape wins over activation. Any already-held button must be released
    /// before a drag, and cancelling a drag swallows its release as well.
    /// Non-finite positions and loss of the pointer during a drag cancel.
    pub fn update(
        &mut self,
        shortcut_down: bool,
        escape: bool,
        pointer: Option<Vec2>,
        buttons: MouseButtons,
    ) -> SelectionEvent {
        let activation = shortcut_down && !self.shortcut_down;
        self.shortcut_down = shortcut_down;
        let any = buttons.0 != 0;
        let left = buttons.has(MouseButtons::LEFT);
        let pointer = pointer.filter(|p| p.x.is_finite() && p.y.is_finite());

        match self.phase {
            Phase::Idle if activation && !escape => {
                self.phase = if any { Phase::AwaitRelease } else { Phase::Ready };
                SelectionEvent::Selecting
            }
            Phase::Idle => SelectionEvent::PassThrough,
            Phase::CancelledUntilRelease => {
                if !any {
                    self.phase = Phase::Idle;
                }
                SelectionEvent::Selecting
            }
            _ if escape => self.cancel(any),
            Phase::AwaitRelease => {
                if !any {
                    self.phase = Phase::Ready;
                }
                SelectionEvent::Selecting
            }
            Phase::Ready => {
                if left && buttons.0 == MouseButtons::LEFT {
                    if let Some(start) = pointer {
                        self.phase = Phase::Dragging { start, current: start };
                    } else {
                        self.phase = Phase::AwaitRelease;
                    }
                } else if any {
                    self.phase = Phase::AwaitRelease;
                }
                SelectionEvent::Selecting
            }
            Phase::Dragging { start, .. } => {
                let Some(current) = pointer else { return self.cancel(any) };
                if buttons.0 & !MouseButtons::LEFT != 0 {
                    return self.cancel(any);
                }
                if left {
                    self.phase = Phase::Dragging { start, current };
                    SelectionEvent::Selecting
                } else {
                    self.phase = Phase::Idle;
                    if start.x == current.x || start.y == current.y {
                        SelectionEvent::Cancelled
                    } else {
                        SelectionEvent::Selected { start, end: current }
                    }
                }
            }
        }
    }

    /// Is the selector visibly active rather than swallowing a cancelled release?
    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::AwaitRelease | Phase::Ready | Phase::Dragging { .. })
    }

    /// Current logical corners for the overlay, if the left button has begun
    /// a drag. Draw the overlay separately from the clean capture source.
    pub fn preview(&self) -> Option<(Vec2, Vec2)> {
        match self.phase {
            Phase::Dragging { start, current } => Some((start, current)),
            _ => None,
        }
    }

    fn cancel(&mut self, buttons_down: bool) -> SelectionEvent {
        self.phase = if buttons_down { Phase::CancelledUntilRelease } else { Phase::Idle };
        SelectionEvent::Cancelled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONE: MouseButtons = MouseButtons(0);
    const LEFT: MouseButtons = MouseButtons(MouseButtons::LEFT);
    const A: Vec2 = Vec2 { x: 80.0, y: 90.0 };
    const B: Vec2 = Vec2 { x: 20.0, y: 30.0 };

    #[test]
    fn backward_drag_reports_actual_release_and_preview() {
        let mut s = Selection::default();
        assert_eq!(s.update(true, false, Some(A), NONE), SelectionEvent::Selecting);
        assert_eq!(s.update(true, false, Some(A), LEFT), SelectionEvent::Selecting);
        assert_eq!(s.preview(), Some((A, A)));
        assert_eq!(s.update(true, false, Some(B), NONE), SelectionEvent::Selected { start: A, end: B });
        assert_eq!(s.preview(), None);
        assert_eq!(s.update(true, false, Some(B), NONE), SelectionEvent::PassThrough);
    }

    #[test]
    fn held_press_and_escape_do_not_leak_release() {
        let mut s = Selection::default();
        assert_eq!(s.update(true, false, Some(A), LEFT), SelectionEvent::Selecting);
        assert_eq!(s.preview(), None);
        s.update(false, false, Some(A), NONE);
        s.update(false, false, Some(A), LEFT);
        assert_eq!(s.preview(), Some((A, A)));
        assert_eq!(s.update(false, true, Some(B), LEFT), SelectionEvent::Cancelled);
        assert_eq!(s.preview(), None);
        assert_eq!(s.update(false, false, Some(B), NONE), SelectionEvent::Selecting);
        assert_eq!(s.update(false, false, Some(B), NONE), SelectionEvent::PassThrough);
    }

    #[test]
    fn invalid_pointer_and_zero_area_do_not_capture() {
        for end in [None, Some(A), Some(Vec2 { x: 22.0, y: f32::INFINITY })] {
            let mut s = Selection::default();
            s.update(true, false, Some(A), NONE);
            s.update(false, false, Some(A), LEFT);
            assert_eq!(s.update(false, false, end, NONE), SelectionEvent::Cancelled);
        }
    }
}
