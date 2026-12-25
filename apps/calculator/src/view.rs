//! App-owned keypad layout fixture, separate from presentation and input policy.
//! A future renderer may replace the stock geometry with a validated design.

mod keypad;

use crate::session::{Display, Session};

/// One region in client pixels, with right and bottom edges excluded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Horizontal extent.
    pub width: u16,
    /// Vertical extent.
    pub height: u16,
}

impl Rect {
    /// Returns whether client point `(x, y)` lies inside this rectangle.
    pub fn contains(self, x: u16, y: u16) -> bool {
        x.checked_sub(self.x).is_some_and(|v| v < self.width)
            && y.checked_sub(self.y).is_some_and(|v| v < self.height)
    }
}

/// A visible control whose identifier belongs to the calculator's registry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Button {
    /// Stable registered action, never a dynamically evaluated expression.
    pub id: &'static str,
    /// Default keypad symbol or localization key for a named action.
    pub label: &'static str,
    /// Rectangle the presentation should use for both display and hit testing.
    pub bounds: Rect,
    /// Whether this snapshot allows pointer hits on this control.
    pub enabled: bool,
}

const PAD: u16 = 8;
const GAP: u16 = 4;
const KEYPAD_Y: u16 = 72;
const MIN_CELL: u16 = 22;

/// A one-frame borrowed view; it does not allocate, copy or truncate results.
///
/// The compositor must separately check focus, owner and frame freshness
/// before dispatch. This is a fixture for the next SDK pilot, not a public
/// window protocol or the production HTML/CSS design.
pub struct View<'a> {
    session: &'a Session,
    width: u16,
    columns: u16,
    cell_width: u16,
    cell_height: u16,
}

impl<'a> View<'a> {
    /// Build a plan for client `width` and `height` in pixels. Dimensions
    /// above 1024 or clients too small for 22-pixel cells return `None`.
    /// Below 280 pixels the layout uses four columns; otherwise eight.
    /// The session is borrowed so its contents and control state agree.
    ///
    /// ```
    /// use calculator::{session::Session, view::View};
    /// let session = Session::default();
    /// let narrow = View::new(&session, 176, 240).unwrap();
    /// assert_eq!(narrow.buttons().count(), 24);
    /// assert!(View::new(&session, 176, 100).is_none());
    /// ```
    pub fn new(session: &'a Session, width: u16, height: u16) -> Option<Self> {
        if width > 1024 || height > 1024 {
            return None;
        }
        let columns = if width < 280 { 4 } else { 8 };
        let rows = keypad::COUNT / columns;
        let cell_width = width.checked_sub(2 * PAD + (columns - 1) * GAP)? / columns;
        let cell_height = height.checked_sub(KEYPAD_Y + PAD + (rows - 1) * GAP)? / rows;
        if cell_width < MIN_CELL || cell_height < MIN_CELL {
            return None;
        }
        Some(Self { session, width, columns, cell_width, cell_height })
    }

    /// Return expression region and full, unmodified text.
    pub fn expression(&self) -> (Rect, &'a str) {
        (Rect { x: PAD, y: PAD, width: self.width - PAD * 2, height: 22 }, self.session.expression())
    }

    /// Return result region and typed display state, including full precision.
    pub fn result(&self) -> (Rect, Display<'a>) {
        (Rect { x: PAD, y: 34, width: self.width - PAD * 2, height: 30 }, self.session.display())
    }

    /// Visit buttons in stable reading order, with their current enabled state.
    pub fn buttons(&self) -> impl ExactSizeIterator<Item = Button> + '_ {
        keypad::KEYS.iter().enumerate().map(|(index, key)| {
            let col = index as u16 % self.columns;
            let row = index as u16 / self.columns;
            let enabled = match key.id {
                "calculator.history.older" => self.session.has_older(),
                "calculator.history.newer" => self.session.has_newer(),
                "calculator.copy" => !self.session.expression().is_empty(),
                _ => true,
            };
            Button {
                id: key.id,
                label: key.label,
                bounds: Rect {
                    x: PAD + col * (self.cell_width + GAP),
                    y: KEYPAD_Y + row * (self.cell_height + GAP),
                    width: self.cell_width,
                    height: self.cell_height,
                },
                enabled,
            }
        })
    }

    /// Returns the registered ID at client point `(x, y)`, or `None` for
    /// a gap, non-control or disabled button. Does not dispatch the action.
    pub fn hit(&self, x: u16, y: u16) -> Option<&'static str> {
        self.buttons().find(|b| b.enabled && b.bounds.contains(x, y)).map(|b| b.id)
    }
}

#[cfg(test)]
mod tests;
