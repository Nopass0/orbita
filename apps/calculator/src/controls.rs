//! Calculator-owned adapter for registered controls. It does not receive raw
//! keyboard events, arbitrate focus, access the clipboard or open a window.

use core::str;

use orbita_calc::editor::EXPRESSION_CAPACITY;

use crate::session::{Action, Outcome, PASTE_LIMIT, Session};

/// One event that a future window adapter has already authorized and dispatched.
///
/// The caller is responsible for verifying the owner and focus generation.
/// A markup control never carries arbitrary text or clipboard data.
pub enum Input<'a> {
    /// An exact identifier from the calculator's built-in registry.
    Control(&'a str),
    /// UTF-8 text received from a focused text input.
    Text(&'a [u8]),
    /// Bytes supplied by an explicitly authorized paste request.
    Paste(&'a [u8]),
}

/// An event rejected before it reached the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    /// No action with this identifier is registered by this app.
    UnknownControl,
    /// The payload exceeds this event type's byte limit.
    TooLong,
    /// The payload is not valid UTF-8.
    InvalidText,
}

/// A bounded owned copy that can outlive the session's next edit.
#[derive(Debug, PartialEq, Eq)]
pub struct ClipboardPayload {
    bytes: [u8; EXPRESSION_CAPACITY],
    len: usize,
}

impl ClipboardPayload {
    /// Returns the exact UTF-8 bytes, excluding unused capacity.
    ///
    /// This result does not itself grant permission to write the clipboard.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Copies a valid string into bounded storage without a heap allocation.
    fn from_text(text: &str) -> Result<Self, InputError> {
        let mut bytes = [0; EXPRESSION_CAPACITY];
        bytes.get_mut(..text.len()).ok_or(InputError::TooLong)?
            .copy_from_slice(text.as_bytes());
        Ok(Self { bytes, len: text.len() })
    }
}

/// The only external effect a calculator action may propose.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// No external effect; render the current session snapshot if necessary.
    None,
    /// Offer these bytes to the system clipboard after a focus/permission check.
    Copy(ClipboardPayload),
}

const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// Map an exact registered identifier to a typed operation. No string is ever
/// evaluated as code, and no unknown control can be forwarded to another app.
fn registered(session: &Session, id: &str) -> Option<Action<'static>> {
    if let Some([digit @ b'0'..=b'9']) = id.strip_prefix("calculator.digit.").map(str::as_bytes) {
        return Some(Action::Text(DIGITS[(digit - b'0') as usize]));
    }
    Some(match id {
        "calculator.mode" => Action::Mode(session.mode().next()),
        "calculator.functions" => Action::NextFunctions,
        "calculator.fn1" => Action::Function(0),
        "calculator.fn2" => Action::Function(1),
        "calculator.fn3" => Action::Function(2),
        "calculator.decimal.point" => Action::Text("."),
        "calculator.decimal.comma" => Action::Text(","),
        "calculator.add" => Action::Text("+"),
        "calculator.subtract" => Action::Text("-"),
        "calculator.multiply" => Action::Text("*"),
        "calculator.divide" => Action::Text("/"),
        "calculator.group.open" => Action::Text("("),
        "calculator.group.close" => Action::Text(")"),
        "calculator.backspace" => Action::Backspace,
        "calculator.clear" => Action::Clear,
        "calculator.submit" => Action::Submit,
        "calculator.history.older" => Action::Older,
        "calculator.history.newer" => Action::Newer,
        "calculator.copy" => Action::Copy,
        _ => return None,
    })
}

/// Check the byte bound before attempting to decode the payload.
fn decode(bytes: &[u8], max: usize) -> Result<&str, InputError> {
    if bytes.len() > max {
        return Err(InputError::TooLong);
    }
    str::from_utf8(bytes).map_err(|_| InputError::InvalidText)
}

/// Translate an admitted event, mutate the local model and return its effect.
///
/// Text input accepts at most 128 bytes; pasted input accepts at most 256.
/// An unknown name, invalid UTF-8 or oversized event leaves the model intact.
/// Valid UTF-8 that the calculator does not accept is reported by the model's
/// typed display state, not forwarded somewhere else.
///
/// ```
/// use calculator::{controls::{route, Effect, Input}, session::Session};
/// let mut app = Session::default();
/// route(&mut app, Input::Text(b"0,1+0.2")).unwrap();
/// route(&mut app, Input::Control("calculator.submit")).unwrap();
/// let Effect::Copy(copy) = route(&mut app, Input::Control("calculator.copy")).unwrap() else {
///     panic!("copy effect expected");
/// };
/// assert_eq!(copy.as_bytes(), b"0.3");
/// ```
pub fn route(session: &mut Session, input: Input<'_>) -> Result<Effect, InputError> {
    let action = match input {
        Input::Control(id) => registered(session, id).ok_or(InputError::UnknownControl)?,
        Input::Text(bytes) => Action::Text(decode(bytes, EXPRESSION_CAPACITY)?),
        Input::Paste(bytes) => Action::Paste(decode(bytes, PASTE_LIMIT)?),
    };
    match session.apply(action) {
        Outcome::None => Ok(Effect::None),
        Outcome::Copy(value) => ClipboardPayload::from_text(value).map(Effect::Copy),
    }
}

#[cfg(test)]
mod tests;
