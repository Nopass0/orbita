//! Small in-memory clipboard for text and separately typed screenshot PNGs.
//!
//! No disk history or host sharing. The screenshot slot is only available
//! to the active factory Paint canvas through a one-shot paste gesture.

use alloc::{
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};

use crate::screenshot::{CaptureError, CapturePreview, RegionImage};

/// Maximum accepted text size, measured in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// A clipboard write that exceeds the desktop text limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextTooLarge;

/// Shared clipboard and file limit. A 1920×1080 RGB8 PNG fits even without compression.
pub const MAX_PNG_BYTES: usize = orbita_abi::nr::VIEW_PASTE_PNG_LIMIT;

/// Why a trusted captured PNG was not accepted by the clipboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PngClipboardError {
    /// The encoded PNG would exceed [MAX_PNG_BYTES].
    TooLarge,
    /// The capture could not be encoded.
    Encode(CaptureError),
    /// A requested bounded preview could not be prepared.
    Preview(CaptureError),
    /// No further unique image identifiers can be issued this session.
    IdentifierExhausted,
}

/// Identifies one successful capture in its originating desktop session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureKey(u64);

/// In-memory clipboard for the current desktop session.
#[derive(Default)]
pub struct Clipboard {
    text: String,
    png: Option<Arc<Vec<u8>>>,
    // Separate from CaptureKey. A newer text copy cancels pasting without
    // disabling the explicit save/open actions on the existing screenshot.
    paste_epoch: Option<Arc<()>>,
    preview: Option<CapturePreview>,
    generation: u64,
}

impl Clipboard {
    /// Borrow the exact opaque RGB8 image/png bytes, if present.
    pub fn png(&self) -> Option<&[u8]> {
        self.png.as_ref().map(|png| png.as_slice())
    }

    /// Return the identifier for the image that is currently available.
    pub fn capture_key(&self) -> Option<CaptureKey> {
        self.png.as_ref().map(|_| CaptureKey(self.generation))
    }

    /// Borrow PNG bytes only if the intended capture is still in this slot.
    /// Replacing or clearing the image invalidates older identifiers.
    pub fn png_for(&self, key: CaptureKey) -> Option<&[u8]> {
        if self.capture_key() != Some(key) {
            return None;
        }
        self.png()
    }

    /// Borrow this exact capture's bounded thumbnail without decoding a PNG.
    ///
    /// Replacing or clearing the image invalidates the old key. Ordinary PNG
    /// writes intentionally have no thumbnail. Text edits do not change either.
    pub fn preview_for(&self, key: CaptureKey) -> Option<&CapturePreview> {
        (self.capture_key() == Some(key)).then_some(())?;
        self.preview.as_ref()
    }

    /// Encode and replace the image slot with a trusted software capture.
    ///
    /// Bounds the encoded PNG to [MAX_PNG_BYTES]. Failure preserves both
    /// slots. A successful replacement keeps the existing text.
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
        self.replace_capture(image, None)
    }

    /// Atomically replace PNG and thumbnail with data from the same trusted crop.
    ///
    /// The optional UI path supplies a physical-pixel viewport. Even a large
    /// viewport is capped at 512×288 by [CapturePreview]. If either encoding or
    /// thumbnail preparation fails, both prior image values and the key survive;
    /// no text, file, notification or process clipboard permission is affected.
    pub fn set_capture_png_with_preview(
        &mut self,
        image: &RegionImage,
        viewport: (usize, usize),
    ) -> Result<(), PngClipboardError> {
        self.replace_capture(image, Some(viewport))
    }

    /// Check the cap and prepare all outputs before assigning a new key.
    fn replace_capture(
        &mut self,
        image: &RegionImage,
        viewport: Option<(usize, usize)>,
    ) -> Result<(), PngClipboardError> {
        let next = self
            .generation
            .checked_add(1)
            .ok_or(PngClipboardError::IdentifierExhausted)?;
        let preview = viewport.map(|bounds| CapturePreview::from_region(image, bounds))
            .transpose().map_err(PngClipboardError::Preview)?;
        let encoded = image.encode_bounded_png(MAX_PNG_BYTES).map_err(|error| match error {
            CaptureError::TooLarge => PngClipboardError::TooLarge,
            error => PngClipboardError::Encode(error),
        })?;
        self.generation = next;
        self.png = Some(Arc::new(encoded));
        self.paste_epoch = Some(Arc::new(()));
        self.preview = preview;
        Ok(())
    }

    /// Remove the current image without touching text.
    pub fn clear_png(&mut self) {
        self.paste_epoch = None;
        self.png = None;
        self.preview = None;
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
        self.paste_epoch = None;
        self.text.clear();
        self.text.push_str(text);
        Ok(())
    }
}

// Held by a single focused canvas. The owner, not the caption or HTML,
// is selected by the desktop bridge using the pinned factory executable.
pub(crate) struct PaintTarget {
    pub(crate) owner: u32,
    pub(crate) window: u64,
}

// Queued events cannot retain old PNG buffers or extend the lifetime of
// another window's focus. The upload only holds strong data during a copy.
pub(crate) struct ImagePaste {
    target: Weak<PaintTarget>,
    current: Weak<()>,
    image: Weak<Vec<u8>>,
}

impl ImagePaste {
    pub(crate) fn capture(clipboard: &Clipboard, target: &Arc<PaintTarget>) -> Option<Self> {
        Some(Self {
            target: Arc::downgrade(target),
            current: Arc::downgrade(clipboard.paste_epoch.as_ref()?),
            image: Arc::downgrade(clipboard.png.as_ref()?),
        })
    }

    pub(crate) fn image(&self, owner: u32, window: u64) -> Option<Arc<Vec<u8>>> {
        let target = self.target.upgrade()?;
        if owner != target.owner || window != target.window {
            return None;
        }
        self.current.upgrade()?;
        self.image.upgrade()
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
    fn image_replacement_and_clear_never_retarget_older_keys() {
        use crate::screenshot::SoftwareFrame;
        let mut clipboard = Clipboard::default();
        let crop = SoftwareFrame::new(&[0xabcdef], 1, 1, 1)
            .unwrap()
            .capture((0.0, 0.0), (1.0, 1.0), 1.0)
            .unwrap();
        assert_eq!(clipboard.capture_key(), None);
        clipboard.set_capture_png(&crop).unwrap();
        let first = clipboard.capture_key().unwrap();
        assert_eq!(clipboard.png_for(first), clipboard.png());
        clipboard.set_text("text").unwrap();
        assert_eq!(clipboard.capture_key(), Some(first));
        clipboard.set_capture_png(&crop).unwrap();
        let second = clipboard.capture_key().unwrap();
        assert_ne!(first, second, "identical pixels are still a new capture");
        assert_eq!(clipboard.png_for(first), None);
        clipboard.clear_png();
        assert_eq!(clipboard.png_for(second), None);
        clipboard.set_capture_png(&crop).unwrap();
        assert_ne!(clipboard.capture_key(), Some(second));
        clipboard.generation = u64::MAX;
        let current = clipboard.capture_key().unwrap();
        assert_eq!(
            clipboard.set_capture_png(&crop),
            Err(PngClipboardError::IdentifierExhausted)
        );
        assert_eq!(clipboard.capture_key(), Some(current));
        assert_eq!(clipboard.text(), "text");
    }

    #[test]
    fn full_hd_clipboard_keeps_original_pixels_and_independent_thumbnail() {
        use crate::screenshot::SoftwareFrame;

        let pixels: Vec<_> = (0..1920 * 1080)
            .map(|i| ((i % 1920) * 255) ^ ((i / 1920) << 16))
            .collect();
        let image = SoftwareFrame::new(&pixels, 1920, 1080, 1920)
            .unwrap()
            .capture((1920.0, 1080.0), (0.0, 0.0), 1.0)
            .unwrap();
        let mut clipboard = Clipboard::default();
        clipboard.set_capture_png_with_preview(&image, (1920, 1080)).unwrap();
        let key = clipboard.capture_key().unwrap();
        assert_eq!(clipboard.preview_for(key).unwrap().size(), (512, 288));
        let png = clipboard.png_for(key).unwrap();
        assert!(png.len() < 1024 * 1024);
        let mut reader = png::Decoder::new(png).read_info().unwrap();
        let mut rgb = alloc::vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut rgb).unwrap();
        assert_eq!((info.width, info.height), (1920, 1080));
        assert_eq!(rgb.as_slice(), image.rgb());
    }

    #[test]
    fn typed_image_keeps_text_and_rejected_crop_preserves_both_slots() {
        use crate::screenshot::SoftwareFrame;

        let mut clipboard = Clipboard::default();
        clipboard.set_text("старый текст").unwrap();
        let tiny = SoftwareFrame::new(&[0x12_3456, 0xa0_b1c2], 2, 1, 2)
            .unwrap()
            .capture((0.0, 0.0), (2.0, 1.0), 1.0)
            .unwrap();
        clipboard.set_capture_png_with_preview(&tiny, (2, 1)).unwrap();
        let key = clipboard.capture_key().unwrap();
        let exact = tiny.encode_png().unwrap();
        assert_eq!(clipboard.png(), Some(exact.as_slice()));
        let mut decoder = png::Decoder::new(exact.as_slice()).read_info().unwrap();
        let mut pixels = [0; 6];
        decoder.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [0x12, 0x34, 0x56, 0xa0, 0xb1, 0xc2]);
        assert_eq!(clipboard.text(), "старый текст");

        let oversize = crate::screenshot::tests::noisy_crop();
        assert_eq!(
            clipboard.set_capture_png_with_preview(&oversize, (512, 288)),
            Err(PngClipboardError::TooLarge)
        );
        assert_eq!(clipboard.capture_key(), Some(key));
        assert_eq!(clipboard.preview_for(key).unwrap().pixels(), &[0x12_3456, 0xa0_b1c2]);
        assert_eq!(clipboard.text(), "старый текст");
        clipboard.set_text("new text").unwrap();
        assert_eq!(clipboard.png(), Some(exact.as_slice()));
        clipboard.clear_png();
        assert_eq!(clipboard.png(), None);
        assert_eq!(clipboard.text(), "new text");
    }
}
