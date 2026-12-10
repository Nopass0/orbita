//! Small in-memory clipboard for text and separately typed screenshot PNGs.
//!
//! This service has no disk history, host sharing, or native-app ABI yet.

use alloc::{string::String, vec::Vec};

use crate::screenshot::{CaptureError, RegionImage};

/// Maximum accepted text size, measured in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// A clipboard write that exceeds the desktop text limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextTooLarge;

/// Maximum encoded bytes in the screenshot clipboard slot.
pub const MAX_PNG_BYTES: usize = 1024 * 1024;

/// Why a trusted captured PNG was not accepted by the clipboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PngClipboardError {
    /// The encoded PNG would exceed [MAX_PNG_BYTES].
    TooLarge,
    /// The capture could not be encoded.
    Encode(CaptureError),
}

/// In-memory clipboard for the current desktop session.
#[derive(Default)]
pub struct Clipboard {
    text: String,
    png: Option<Vec<u8>>,
}

impl Clipboard {
    /// Borrow the exact opaque RGB8 image/png bytes, if present.
    pub fn png(&self) -> Option<&[u8]> {
        self.png.as_deref()
    }

    /// Encode and replace the image slot with a trusted software capture.
    ///
    /// Rejects oversize data before allocation. Failure preserves both
    /// slots. Success changes only the image, not the existing text.
    /// This does not grant any process permission to inspect the clipboard.
    ///
    /// ```
    /// use orbita_ui::{clipboard::Clipboard, screenshot::SoftwareFrame};
    /// let mut clipboard = Clipboard::default();
    /// let crop = SoftwareFrame::new(&[0x123456], 1, 1, 1).unwrap()
    ///     .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
    /// clipboard.set_capture_png(&crop).unwrap();
    /// assert!(clipboard.png().unwrap().starts_with(b"\x89PNG"));
    /// ```
    pub fn set_capture_png(&mut self, image: &RegionImage) -> Result<(), PngClipboardError> {
        if image.encoded_png_len() > MAX_PNG_BYTES {
            return Err(PngClipboardError::TooLarge);
        }
        let encoded = image.encode_png().map_err(PngClipboardError::Encode)?;
        self.png = Some(encoded);
        Ok(())
    }

    /// Remove the current image without touching text.
    pub fn clear_png(&mut self) {
        self.png = None;
    }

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

    #[test]
    fn typed_image_keeps_text_and_rejected_crop_preserves_both_slots() {
        use crate::screenshot::SoftwareFrame;
        use alloc::vec;

        let mut clipboard = Clipboard::default();
        clipboard.set_text("старый текст").unwrap();
        let tiny = SoftwareFrame::new(&[0x12_3456, 0xa0_b1c2], 2, 1, 2).unwrap()
            .capture((0.0, 0.0), (2.0, 1.0), 1.0).unwrap();
        clipboard.set_capture_png(&tiny).unwrap();
        let exact = tiny.encode_png().unwrap();
        assert_eq!(clipboard.png(), Some(exact.as_slice()));
        let mut decoder = png::Decoder::new(exact.as_slice()).read_info().unwrap();
        let mut pixels = [0; 6];
        decoder.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [0x12, 0x34, 0x56, 0xa0, 0xb1, 0xc2]);
        assert_eq!(clipboard.text(), "старый текст");

        let large = vec![0u32; 600 * 600];
        let oversize = SoftwareFrame::new(&large, 600, 600, 600).unwrap()
            .capture((0.0, 0.0), (600.0, 600.0), 1.0).unwrap();
        assert_eq!(clipboard.set_capture_png(&oversize), Err(PngClipboardError::TooLarge));
        clipboard.set_text("new text").unwrap();
        assert_eq!(clipboard.png(), Some(exact.as_slice()));
        clipboard.clear_png();
        assert_eq!(clipboard.png(), None);
        assert_eq!(clipboard.text(), "new text");
    }

}
