//! Parse data-only Orbita keyboard layout packs. This is an SDK validator,
//! not a system registry or an input event API.

mod owned;
mod owned_registry;
mod registry;
pub use owned::{OwnedLayout, OwnedLayoutError, OwnedLayoutReadError};
pub use owned_registry::{OwnedRegistry, OwnedRegistryError};
pub use registry::{MAX_LAYOUTS, Registry, RegistryError};

/// Maximum bytes, including the headers and all mappings.
pub const MAX_BYTES: usize = 4096;
const VERSION: &str = "orbita-keyboard-layout-v1";
const TABLE_LEN: usize = 0x65;

/// Why a layout could not be accepted. Line numbers are one-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// Input exceeds the maximum file size.
    TooLarge,
    /// Input is not UTF-8.
    Encoding,
    /// Missing or unsupported format header.
    Version,
    /// Missing or malformed stable layout ID.
    Id,
    /// Missing or malformed display label.
    Label,
    /// No mappings were supplied.
    Empty,
    /// The row has invalid fields, key usage or text scalars.
    Mapping(usize),
    /// The key usage repeats or precedes its predecessor.
    Order(usize),
}

/// A validated layout with constant-time, allocation-free lookups.
/// IDs and labels borrow the source. The table owns the parsed scalars.
#[derive(Debug)]
pub struct Layout<'a> {
    id: &'a str,
    label: &'a str,
    map: [[u32; 2]; TABLE_LEN],
}

impl<'a> Layout<'a> {
    /// Parse a UTF-8 file with version, ID, label and sorted tab-separated rows.
    ///
    /// Returns an indexed layout or the first [LayoutError]. The first column
    /// is a keyboard HID usage in uppercase hex; the next two are hexadecimal
    /// Unicode scalars for base and Shift. LF and CRLF are accepted.
    /// Replace the previous layout only on success.
    ///
    /// ```ignore
    /// use orbita_sdk::keyboard_layout::Layout;
    /// let layout = Layout::parse(b"orbita-keyboard-layout-v1\ndemo\nDemo\n1E\t0031\t0021\n").unwrap();
    /// assert_eq!(layout.text_for(0x1e, true), Some('!'));
    /// ```
    pub fn parse(bytes: &'a [u8]) -> Result<Self, LayoutError> {
        if bytes.len() > MAX_BYTES {
            return Err(LayoutError::TooLarge);
        }
        let mut lines = core::str::from_utf8(bytes).map_err(|_| LayoutError::Encoding)?.lines();
        if lines.next() != Some(VERSION) {
            return Err(LayoutError::Version);
        }
        let id = lines.next().filter(|id| valid_id(id)).ok_or(LayoutError::Id)?;
        let label = lines.next()
            .filter(|label| !label.is_empty() && label.len() <= 96 && label.trim() == *label
                && label.chars().all(safe_text))
            .ok_or(LayoutError::Label)?;
        let mut map = [[0; 2]; TABLE_LEN];
        let mut previous = 0;
        for (index, row) in lines.enumerate() {
            let line = index + 4;
            let (usage, pair) = row.split_once('\t').ok_or(LayoutError::Mapping(line))?;
            let (base, shifted) = pair.split_once('\t').ok_or(LayoutError::Mapping(line))?;
            let usage = hex(usage, 2, 2).filter(|v| is_text_usage(*v))
                .ok_or(LayoutError::Mapping(line))?;
            if usage <= previous {
                return Err(LayoutError::Order(line));
            }
            let base = scalar(base).ok_or(LayoutError::Mapping(line))?;
            let shifted = scalar(shifted).ok_or(LayoutError::Mapping(line))?;
            map[usage as usize] = [base, shifted];
            previous = usage;
        }
        if previous == 0 {
            return Err(LayoutError::Empty);
        }
        Ok(Self { id, label, map })
    }

    /// Return the stable ASCII identifier, independent of UI language.
    pub fn id(&self) -> &'a str { self.id }

    /// Return the validated UTF-8 display label.
    pub fn label(&self) -> &'a str { self.label }

    /// Look up a Keyboard/Keypad-page HID usage under base or Shift.
    ///
    /// Returns the mapped character or None for unlisted keys. There is no
    /// implicit fallback, Ctrl/Alt, Caps Lock, composition or event dispatch.
    pub fn text_for(&self, usage: u8, shift: bool) -> Option<char> {
        lookup(&self.map, usage, shift)
    }
}

fn lookup(map: &[[u32; 2]; TABLE_LEN], usage: u8, shift: bool) -> Option<char> {
    let value = map.get(usize::from(usage))?[usize::from(shift)];
    if value == 0 { None } else { char::from_u32(value) }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32
        && id.as_bytes()[0].is_ascii_lowercase()
        && id.split('-').all(|s| !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

fn is_text_usage(usage: u32) -> bool {
    matches!(usage, 0x04..=0x27 | 0x2c..=0x38 | 0x64)
}

fn safe_text(value: char) -> bool {
    !value.is_control()
        && !matches!(value, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn hex(text: &str, min: usize, max: usize) -> Option<u32> {
    if !(min..=max).contains(&text.len()) {
        return None;
    }
    text.bytes().try_fold(0, |value, b| {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'A'..=b'F' => 10 + b - b'A',
            _ => return None,
        };
        Some((value << 4) | u32::from(digit))
    })
}

fn scalar(text: &str) -> Option<u32> {
    let value = hex(text, 4, 6)?;
    char::from_u32(value).filter(|&c| safe_text(c)).map(u32::from)
}

#[cfg(test)]
mod tests;
