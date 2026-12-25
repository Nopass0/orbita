//! Bounded input FIFO for the one currently focused SDK window.

/// Maximum number of pending events. The desktop never allocates per event.
pub const MAX_PENDING_INPUT: usize = 32;

/// Normalized keyboard input; system shortcuts stay with the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// One printable Unicode scalar, not a raw keyboard code.
    Text(char),
    /// Remove the preceding text element.
    Backspace,
    /// Move focus or complete according to the app's own policy.
    Tab,
    /// Confirm or insert a newline according to the app's own policy.
    Enter,
}

/// Reasons the desktop did not enqueue an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputRejection {
    /// The desktop does not currently focus a live SDK window.
    NoFocus,
    /// A control scalar was supplied instead of a normalized key event.
    ControlCharacter,
    /// The queue is at capacity; existing events stay in order.
    Full,
}

/// Fixed-capacity queue belonging to a single foreground focus lifetime.
#[derive(Default)]
pub(super) struct PendingInput {
    events: [Option<InputEvent>; MAX_PENDING_INPUT],
    front: usize,
    len: usize,
}

impl PendingInput {
    /// Append an event if space remains. On failure, the queue is unchanged.
    pub(super) fn push(&mut self, event: InputEvent) -> Result<(), InputRejection> {
        if self.len == MAX_PENDING_INPUT {
            return Err(InputRejection::Full);
        }
        let position = (self.front + self.len) % MAX_PENDING_INPUT;
        self.events[position] = Some(event);
        self.len += 1;
        Ok(())
    }

    /// Remove the oldest event, or return `None` if the queue is empty.
    pub(super) fn pop(&mut self) -> Option<InputEvent> {
        if self.len == 0 {
            return None;
        }
        let result = self.events[self.front].take();
        self.front = (self.front + 1) % MAX_PENDING_INPUT;
        self.len -= 1;
        result
    }

    /// Discard every queued event on a focus-lifetime change.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}
