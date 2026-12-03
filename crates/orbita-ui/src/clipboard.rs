//! Small in-memory text clipboard used by focused controls in the desktop.
//!
//! This service has no disk history, host sharing, or native-app ABI yet.

use alloc::string::String;

/// Maximum accepted text size, measured in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// A clipboard write that exceeds the desktop text limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextTooLarge;

/// In-memory text clipboard for the current desktop session.
#[derive(Default)]
pub struct Clipboard {
    text: String,
}

impl Clipboard {
    /// Returns the latest text as a borrowed slice. Empty means no text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Copies `text` to the clipboard, reusing storage when possible.
    ///
    /// # Errors
    ///
    /// Returns [`TextTooLarge`] on inputs larger than [`MAX_TEXT_BYTES`].
    /// A rejection keeps the previous payload and performs no allocation.
    ///
    /// # Examples
    ///
    /// ```
    /// use orbita_ui::clipboard::Clipboard;
    /// let mut clipboard = Clipboard::default();
    /// clipboard.set_text("Orbita").unwrap();
    /// assert_eq!(clipboard.text(), "Orbita");
    /// ```
    pub fn set_text(&mut self, text: &str) -> Result<(), TextTooLarge> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(TextTooLarge);
        }
        self.text.clear();
        self.text.push_str(text);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_in_bytes_and_rejection_is_atomic() {
        let mut clipboard = Clipboard::default();
        let at_limit = "я".repeat(MAX_TEXT_BYTES / 2);
        assert_eq!(clipboard.set_text(&at_limit), Ok(()));
        assert_eq!(
            clipboard.set_text(&"🌕".repeat(MAX_TEXT_BYTES / 4 + 1)),
            Err(TextTooLarge)
        );
        assert_eq!(clipboard.text(), at_limit);
        assert_eq!(clipboard.set_text(""), Ok(()));
        assert_eq!(clipboard.text(), "");
    }
}
