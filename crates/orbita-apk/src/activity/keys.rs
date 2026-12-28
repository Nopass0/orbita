//! Focused D-pad navigation and two activation buttons. The precise set is
//! intentional: this API cannot observe typed letters or system shortcuts.
use super::*;
use crate::dex::KeyOp;

/// Android's stable KeyEvent codes for navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum KeyCode {
    /// KEYCODE_DPAD_UP
    Up = 19,
    /// KEYCODE_DPAD_DOWN
    Down = 20,
    /// KEYCODE_DPAD_LEFT
    Left = 21,
    /// KEYCODE_DPAD_RIGHT
    Right = 22,
    /// KEYCODE_SPACE
    Space = 62,
    /// KEYCODE_ENTER
    Enter = 66,
}

impl KeyCode {
    fn slot(self) -> usize {
        match self {
            Self::Up => 0,
            Self::Down => 1,
            Self::Left => 2,
            Self::Right => 3,
            Self::Space => 4,
            Self::Enter => 5,
        }
    }
}

/// One unmodified hardware event delivered to the focused Activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Only the six supported navigation and activation keys.
    pub code: KeyCode,
    /// Initial presses and auto-repeats are true, releases false.
    pub down: bool,
}

/// One compositor frame shares a single execution and allocation budget.
pub const MAX_KEY_EVENTS: usize = 16;

#[derive(Default, Clone)]
pub(super) struct Keys([u16; 6]);

impl Keys {
    fn next(&mut self, event: KeyEvent) -> Option<u16> {
        let count = &mut self.0[event.code.slot()];
        if event.down {
            let repeat = *count;
            *count = count.saturating_add(1);
            Some(repeat)
        } else if *count > 0 {
            *count = 0;
            Some(0)
        } else {
            // A release that originated in another window is not input.
            None
        }
    }
}

impl Activity {
    /// Whether this screen handles hardware navigation events.
    pub fn accepts_keys(&self) -> bool {
        !self.closed
            && self.camera_request().is_none()
            && self.media_request().is_none()
            && self.web_request().is_none()
            && self.state.screen.key_handlers.iter().any(Option::is_some)
    }

    /// Drop held keys on focus change or an intervening modal surface.
    pub fn reset_keys(&mut self) {
        self.state.keys = Keys::default();
    }

    /// Deliver one focused batch in order. A malformed callback cannot commit
    /// a partially applied update. Return true if an event was consumed.
    pub fn key_events(&mut self, events: &[KeyEvent]) -> Result<bool> {
        if !self.accepts_keys() || events.is_empty() {
            return Ok(false);
        }
        if events.len() > MAX_KEY_EVENTS {
            self.reset_keys();
            return Err(Error::Budget);
        }
        let mut state = self.state.clone();
        let mut budget = Budget::new(&state)?;
        let mut consumed = false;
        for &event in events {
            let Some(repeat) = state.keys.next(event) else {
                continue;
            };
            let Some(handler) = state.screen.key_handlers[usize::from(!event.down)] else {
                continue;
            };
            let code = event.code as i32;
            let args = [Value::This, Value::Int(code), Value::Key(event, repeat)];
            let frame = Frame::new(&self.program, handler, &args)?;
            budget.gesture =
                event.down && repeat == 0 && matches!(event.code, KeyCode::Space | KeyCode::Enter);
            let handled = state
                .run(&self.program, frame, &mut budget)?
                .ok_or(Bad)?
                .int()?;
            if !matches!(handled, 0 | 1) {
                return Err(Bad);
            }
            consumed |= handled == 1;
            if state.pending.is_some() || state.camera.pending.is_some() || state.media.is_some() {
                // Never retarget the tail of a batch to a new screen.
                state.keys = Keys::default();
                break;
            }
        }
        drop(budget);
        self.publish(state)?;
        Ok(consumed)
    }
}

pub(super) fn call(op: KeyOp, params: &[Value]) -> Result<Value> {
    use KeyOp::*;
    let n = match (op, params) {
        (Action, [Value::Key(e, _)]) => i32::from(!e.down),
        (Code, [Value::Key(e, _)]) => e.code as i32,
        (Repeat, [Value::Key(_, count)]) => i32::from(*count),
        (Meta, [Value::Key(..)]) => 0,
        (Unmodified, [Value::Key(..)]) => 1,
        (BaseDown | BaseUp, [Value::This, Value::Int(key), Value::Key(event, _)])
            if *key == event.code as i32 && event.down == (op == BaseDown) =>
        {
            0
        }
        _ => return Err(Bad),
    };
    Ok(Value::Int(n))
}
