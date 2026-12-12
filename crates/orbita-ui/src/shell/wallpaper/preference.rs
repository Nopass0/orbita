//! Versioned serialization for one already committed built-in wallpaper.
//! This module does not read, write, or choose a filesystem location.

use super::Wallpaper;

/// Fixed version-one record length including prefix and zero padding.
pub const RECORD_BYTES: usize = 32;
const MAGIC: &[u8; 4] = b"OWP\x01";
const KEY_START: usize = MAGIC.len() + 1;

/// Encode the caller's committed wallpaper. Numbers and localized titles
/// are not persisted; unused bytes are zero.
///
/// ```
/// use orbita_ui::shell::{Wallpaper, wallpaper::preference};
/// let stored = preference::encode(Wallpaper::CloudCastle);
/// assert_eq!(preference::decode(&stored), Some(Wallpaper::CloudCastle));
/// ```
pub fn encode(preset: Wallpaper) -> [u8; RECORD_BYTES] {
    let mut out = [0; RECORD_BYTES];
    let key = preset.key().as_bytes();
    out[..MAGIC.len()].copy_from_slice(MAGIC);
    out[MAGIC.len()] = key.len() as u8;
    out[KEY_START..KEY_START + key.len()].copy_from_slice(key);
    out
}

/// Decode `record`, a borrowed slice containing exactly one 32-byte version-one record.
/// Returns `Some(Wallpaper)` for a known preset, or `None` for an unknown key or
/// version, invalid length, nonzero padding, or malformed UTF-8.
/// The function never reads or writes the filesystem; `None` does not select a fallback.
///
/// ```
/// use orbita_ui::shell::{Wallpaper, wallpaper::preference};
/// let stored = preference::encode(Wallpaper::Alpine);
/// assert_eq!(preference::decode(&stored), Some(Wallpaper::Alpine));
/// assert_eq!(preference::decode(&stored[..31]), None);
/// ```
pub fn decode(record: &[u8]) -> Option<Wallpaper> {
    if record.len() != RECORD_BYTES || !record.starts_with(MAGIC) {
        return None;
    }
    let key_len = usize::from(record[MAGIC.len()]);
    let (key, tail) = record[KEY_START..].split_at_checked(key_len)?;
    if tail.iter().any(|&byte| byte != 0) {
        return None;
    }
    Wallpaper::from_key(core::str::from_utf8(key).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stable_key_round_trips_with_zero_padding() {
        for preset in Wallpaper::ALL {
            let data = encode(preset);
            assert_eq!(&data[..5], &[b'O', b'W', b'P', 1, preset.key().len() as u8]);
            let (key, tail) = data[KEY_START..].split_at(preset.key().len());
            assert_eq!(key, preset.key().as_bytes());
            assert!(tail.iter().all(|&byte| byte == 0));
            assert_eq!(decode(&data), Some(preset));
        }
    }

    #[test]
    fn rejects_wrong_version_truncation_unknown_keys_and_nonzero_padding() {
        let data = encode(Wallpaper::Alpine);
        for n in 0..RECORD_BYTES {
            assert_eq!(decode(&data[..n]), None);
        }
        assert_eq!(decode(&[0; RECORD_BYTES + 1]), None);
        for (offset, value) in [(0, 0), (3, 2), (4, 0), (4, 255), (5, 0xff), (31, 1)] {
            let mut bytes = data;
            bytes[offset] = value;
            assert_eq!(decode(&bytes), None, "offset={offset}");
        }
        let mut renamed = data;
        renamed[5..11].copy_from_slice(b"fallen");
        assert_eq!(decode(&renamed), None);
    }
}
