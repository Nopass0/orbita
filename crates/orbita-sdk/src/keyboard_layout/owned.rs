//! An independently owned copy of validated keyboard layout data.
use alloc::string::String;
use orbita_abi::keyboard_layout::MappingTable;
use super::{Layout, LayoutError, MAX_BYTES};
use crate::sys::file::{FileError, ReadFile};

/// Why a layout file could not be converted into owned data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedLayoutError {
    /// The file did not pass the same validation as the borrowing parser.
    Invalid(LayoutError),
    /// Memory for the validated ID and label could not be reserved.
    Allocation,
}

/// Why an already-open layout descriptor could not be consumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedLayoutReadError {
    /// The descriptor returned an error before EOF.
    Read(FileError),
    /// Read bytes did not describe a valid bounded layout.
    Layout(OwnedLayoutError),
}

/// An indexed layout whose metadata and mapping outlive the input buffer.
#[derive(Debug)]
pub struct OwnedLayout {
    metadata: String,
    id_len: usize,
    map: MappingTable,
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
        let id_len = borrowed.id().len();
        let mut metadata = String::new();
        metadata.try_reserve_exact(id_len + borrowed.label().len())
            .map_err(|_| OwnedLayoutError::Allocation)?;
        metadata.push_str(borrowed.id());
        metadata.push_str(borrowed.label());
        Ok(Self { metadata, id_len, map: borrowed.into_mapping() })
    }

    /// Read and parse one layout from the current cursor of `file`.
    ///
    /// The caller opens and owns the descriptor. This function observes at
    /// most `MAX_BYTES + 1` bytes, continues across short reads, and never
    /// accepts an oversized valid prefix. It consumes bytes from the
    /// descriptor even on error and does not install or select the layout.
    ///
    /// An I/O error is returned as [OwnedLayoutReadError::Read]; parsing and
    /// allocation errors are returned as [OwnedLayoutReadError::Layout].
    ///
    /// ```ignore
    /// use orbita_sdk::keyboard_layout::{OwnedLayout, OwnedLayoutReadError};
    /// use orbita_sdk::sys::file::ReadFile;
    /// let mut file = ReadFile::open("/home/user/keyboard.orblayout")
    ///     .map_err(OwnedLayoutReadError::Read)?;
    /// let layout = OwnedLayout::read_from(&mut file)?;
    /// file.close().map_err(OwnedLayoutReadError::Read)?;
    /// println!("{}", layout.label());
    /// # Ok::<(), OwnedLayoutReadError>(())
    /// ```
    pub fn read_from(file: &mut ReadFile) -> Result<Self, OwnedLayoutReadError> {
        Self::read_chunks(|out| file.read(out))
    }

    fn read_chunks(mut read: impl FnMut(&mut [u8]) -> Result<usize, FileError>)
        -> Result<Self, OwnedLayoutReadError>
    {
        let mut bytes = [0_u8; MAX_BYTES + 1];
        let mut used = 0;
        loop {
            let chunk = &mut bytes[used..];
            let count = read(chunk).map_err(OwnedLayoutReadError::Read)?;
            if count > chunk.len() {
                return Err(OwnedLayoutReadError::Read(FileError::Io));
            }
            if count == 0 {
                return Self::parse(&bytes[..used]).map_err(OwnedLayoutReadError::Layout);
            }
            used += count;
            if used > MAX_BYTES {
                return Err(OwnedLayoutReadError::Layout(OwnedLayoutError::Invalid(LayoutError::TooLarge)));
            }
        }
    }

    /// Read the validated case-sensitive stable ASCII identifier.
    pub fn id(&self) -> &str { &self.metadata[..self.id_len] }

    /// Read the validated UTF-8 display label.
    pub fn label(&self) -> &str { &self.metadata[self.id_len..] }

    /// Resolve HID usage `usage: u8` for `shift: bool`, as in [Layout::text_for].
    ///
    /// Returns the mapped Unicode character or `None` without allocating.
    pub fn text_for(&self, usage: u8, shift: bool) -> Option<char> {
        self.map.text_for(usage, shift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = b"orbita-keyboard-layout-v1\ndemo\nDemo\n1E\t0031\t0021\n";

    #[test]
    fn layout_read_consumes_short_chunks_and_waits_for_eof() {
        let mut unread = SAMPLE;
        let mut calls = 0;
        let layout = OwnedLayout::read_chunks(|out| {
            let n = unread.len().min(out.len()).min(3);
            out[..n].copy_from_slice(&unread[..n]);
            unread = &unread[n..];
            calls += 1;
            Ok(n)
        }).unwrap();
        assert_eq!(layout.id(), "demo");
        assert_eq!(layout.text_for(0x1e, true), Some('!'));
        assert_eq!(calls, SAMPLE.len().div_ceil(3) + 1);
    }

    #[test]
    fn layout_read_declines_a_valid_prefix_with_one_excess_byte() {
        let mut file = [b' '; MAX_BYTES + 1];
        file[..SAMPLE.len()].copy_from_slice(SAMPLE);
        let mut pos = 0;
        let result = OwnedLayout::read_chunks(|out| {
            let n = (file.len() - pos).min(out.len()).min(4096);
            out[..n].copy_from_slice(&file[pos..pos + n]);
            pos += n;
            Ok(n)
        });
        assert!(matches!(result, Err(OwnedLayoutReadError::Layout(
            OwnedLayoutError::Invalid(LayoutError::TooLarge)
        ))));
        assert_eq!(pos, MAX_BYTES + 1);
    }

    #[test]
    fn layout_read_keeps_descriptor_errors_and_rejects_bad_counts() {
        let mut calls = 0;
        let err = OwnedLayout::read_chunks(|out| {
            calls += 1;
            if calls == 1 {
                out[..SAMPLE.len()].copy_from_slice(SAMPLE);
                Ok(SAMPLE.len())
            } else {
                Err(FileError::BadDescriptor)
            }
        }).unwrap_err();
        assert_eq!(err, OwnedLayoutReadError::Read(FileError::BadDescriptor));
        assert_eq!(OwnedLayout::read_chunks(|out| Ok(out.len() + 1)).unwrap_err(),
            OwnedLayoutReadError::Read(FileError::Io));
    }
}
