//! Clipboard data follows one focused keyboard event. The text is captured
//! synchronously on the desktop, before the next clipboard value can arrive.
use super::Mailbox;
use alloc::string::String;
use orbita_abi::{
    nr::VIEW_COPY_LIMIT,
    window::{CanvasInput, CanvasKey},
};

#[derive(Default)]
pub(super) enum Access {
    #[default]
    None,
    Copy,
    Paste(String),
    TooLarge,
}

/// An ordinary window action or a physical keyboard event with a one-shot
/// permission. A numeric action alone can never grant clipboard access.
pub struct WindowEvent {
    pub(crate) word: u64,
    pub(super) access: Access,
}

impl From<u64> for WindowEvent {
    fn from(word: u64) -> Self {
        Self {
            word,
            access: Access::None,
        }
    }
}

impl WindowEvent {
    pub(crate) fn keyboard(input: CanvasInput, current: &str) -> Option<Self> {
        let word = input.encode()?;
        let access = match input {
            CanvasInput::Key {
                key: CanvasKey::Letter('c' | 'x'),
                ctrl: true,
                shift: false,
            } => Access::Copy,
            CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                ..
            } => {
                if current.len() <= VIEW_COPY_LIMIT {
                    Access::Paste(current.into())
                } else {
                    Access::TooLarge
                }
            }
            _ => Access::None,
        };
        Some(Self { word, access })
    }
}

/// Why an application cannot receive a paste as a complete UTF-8 string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteError {
    /// No paste gesture is being handled by this window.
    Unavailable,
    /// The complete text does not fit. No prefix is returned.
    TooLarge,
}

impl Mailbox {
    /// Check for a focused copy or cut. This does not authorize opening an
    /// application, changing a setting, or reading any clipboard data.
    pub fn copy_permitted(&self) -> bool {
        matches!(self.delivered_access, Access::Copy)
    }

    /// Discard the clipboard operation associated with this input.
    pub fn finish_clipboard(&mut self) {
        self.delivered_access = Access::None;
    }

    /// Consume the snapshot accompanying the delivered Ctrl+V key press.
    /// No later clipboard change is observable through this request.
    pub fn take_paste(&mut self, capacity: usize) -> Result<String, PasteError> {
        match core::mem::take(&mut self.delivered_access) {
            Access::Paste(text) if text.len() <= capacity => Ok(text),
            Access::Paste(_) | Access::TooLarge => Err(PasteError::TooLarge),
            _ => Err(PasteError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PasteError::*;

    fn key(letter: char, payload: &str) -> WindowEvent {
        WindowEvent::keyboard(
            CanvasInput::Key {
                key: CanvasKey::Letter(letter),
                ctrl: true,
                shift: false,
            },
            payload,
        )
        .unwrap()
    }
    #[test]
    fn permission_stays_with_delivery_even_when_next_paste_is_already_queued() {
        let mut b = Mailbox::default();
        b.poll_client(None, || Some(key('v', "Бриз")));
        assert_eq!(b.take_paste(50), Err(Unavailable));
        b.take(1).unwrap();
        b.poll_client(None, || Some(key('v', "Later")));
        assert_eq!(b.take_paste(8).as_deref(), Ok("Бриз"));
        assert_eq!(b.take_paste(8), Err(Unavailable));
        b.take(2).unwrap();
        assert_eq!(b.take_paste(4), Err(TooLarge));
        assert_eq!(b.take_paste(50), Err(Unavailable));
    }
    #[test]
    fn numeric_actions_close_timeout_and_other_windows_have_no_access() {
        let mut a = Mailbox::default();
        let mut b = Mailbox::default();
        let word = key('v', "A").word;
        a.poll_timed(true, None, || Some(word));
        a.take(0).unwrap();
        assert_eq!(a.take_paste(9), Err(Unavailable));
        a.poll_client(None, || Some(key('v', "A")));
        a.take(0).unwrap();
        assert_eq!(b.take_paste(9), Err(Unavailable));
        a.wait(1, 1);
        assert_eq!(a.take_paste(9), Err(Unavailable));
        a.poll_client(None, || Some(key('v', "late")));
        a.poll(false, || None);
        assert_eq!(a.take(4), Some(u64::MAX));
        assert_eq!(a.take_paste(9), Err(Unavailable));
    }
    #[test]
    fn copy_and_paste_are_exclusive_and_never_grant_a_later_event() {
        let mut b = Mailbox::default();
        for c in ['x', 'c', 's'] {
            b.poll_client(None, || Some(key(c, "private")));
            b.take(0).unwrap();
            assert_eq!(b.copy_permitted(), c != 's');
            b.finish_clipboard();
            assert!(!b.copy_permitted());
            assert_eq!(b.take_paste(9), Err(Unavailable));
        }
        let large = "🌍".repeat(VIEW_COPY_LIMIT / 4 + 1);
        b.poll_client(None, || Some(key('v', &large)));
        b.take(0).unwrap();
        assert!(!b.copy_permitted());
        assert_eq!(b.take_paste(usize::MAX), Err(TooLarge));
        b.poll_client(None, || Some(key('v', "")));
        b.take(0).unwrap();
        assert_eq!(b.take_paste(0).as_deref(), Ok(""));
    }
}
