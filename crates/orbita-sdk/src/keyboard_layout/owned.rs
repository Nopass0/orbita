//! An independently owned copy of validated keyboard layout data.
use alloc::string::String;
use super::{Layout, LayoutError, TABLE_LEN, lookup};

/// Why a layout file could not be converted into owned data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedLayoutError {
    /// The file did not pass the same validation as the borrowing parser.
    Invalid(LayoutError),
    /// Memory for the validated ID and label could not be reserved.
    Allocation,
}

/// An indexed layout whose metadata and mapping outlive the input buffer.
#[derive(Debug)]
pub struct OwnedLayout {
    metadata: String,
    id_len: usize,
    map: [[u32; 2]; TABLE_LEN],
}

impl OwnedLayout {
    /// Validate a layout file in `bytes: &[u8]` and return its own copy.
    ///
    /// Only the ASCII ID and the UTF-8 label are allocated; the mapping
    /// has a fixed size. The caller may reuse the read buffer immediately.
    /// This does not open a file, install anything, or change system input.
    ///
    /// # Errors
    ///
    /// Returns [OwnedLayoutError::Invalid] for any validation failure
    /// before allocating, or [OwnedLayoutError::Allocation] on reservation failure.
    ///
    /// # Example (Orbita app target)
    ///
    /// ```ignore
    /// use orbita_sdk::keyboard_layout::OwnedLayout;
    /// let layout = {
    ///     let buffer = b"orbita-keyboard-layout-v1\ndemo\nDemo\n1E\t0031\t0021\n".to_vec();
    ///     OwnedLayout::parse(&buffer).unwrap()
    /// };
    /// assert_eq!(layout.id(), "demo");
    /// assert_eq!(layout.text_for(0x1e, true), Some('!'));
    /// ```
    pub fn parse(bytes: &[u8]) -> Result<Self, OwnedLayoutError> {
        let borrowed = Layout::parse(bytes).map_err(OwnedLayoutError::Invalid)?;
        let id_len = borrowed.id.len();
        let mut metadata = String::new();
        metadata.try_reserve_exact(id_len + borrowed.label.len())
            .map_err(|_| OwnedLayoutError::Allocation)?;
        metadata.push_str(borrowed.id);
        metadata.push_str(borrowed.label);
        Ok(Self { metadata, id_len, map: borrowed.map })
    }

    /// Read the validated case-sensitive stable ASCII identifier.
    pub fn id(&self) -> &str { &self.metadata[..self.id_len] }

    /// Read the validated UTF-8 display label.
    pub fn label(&self) -> &str { &self.metadata[self.id_len..] }

    /// Resolve HID usage `usage: u8` for `shift: bool`, as in [Layout::text_for].
    ///
    /// Returns the mapped Unicode character or `None` without allocating.
    pub fn text_for(&self, usage: u8, shift: bool) -> Option<char> {
        lookup(&self.map, usage, shift)
    }
}
