//! Fixed-size independent choice record; does not install or reorder layouts.

use super::valid_id;

/// One explicitly saved installed layout ID, or the built-in fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstalledPreference {
    id: [u8; 32],
    len: u8,
}

impl InstalledPreference {
    /// Record size: a versioned header, length, and zero-padded ID.
    pub const SIZE: usize = 37;
    /// Dedicated system file, independent of the layout package index.
    pub const PATH: &str = "/etc/orbita-keyboard-choice.oks";

    /// Validate and copy an optional custom ID without allocating.
    /// None represents the existing separately configured built-in layout.
    pub fn new(custom_id: Option<&str>) -> Option<Self> {
        let mut entry = Self { id: [0; 32], len: 0 };
        if let Some(id) = custom_id {
            if !valid_id(id) || matches!(id, "en" | "ru") {
                return None;
            }
            entry.id[..id.len()].copy_from_slice(id.as_bytes());
            entry.len = id.len() as u8;
        }
        Some(entry)
    }

    /// Decode a complete canonical record; unknown versions and padding fail.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let [b'O', b'K', b'S', 1, count, tail @ ..] = bytes else { return None };
        if bytes.len() != Self::SIZE {
            return None;
        }
        let (id, padding) = tail.split_at_checked(usize::from(*count))?;
        if padding.iter().any(|&byte| byte != 0) {
            return None;
        }
        Self::new(if id.is_empty() { None } else { Some(core::str::from_utf8(id).ok()?) })
    }

    /// Serialize the exact bounded record into caller-owned storage.
    ///
    /// ```
    /// use orbita_abi::keyboard_layout::preference::InstalledPreference;
    /// let p = InstalledPreference::new(Some("es")).unwrap();
    /// assert_eq!(InstalledPreference::decode(&p.encode()), Some(p));
    /// ```
    pub fn encode(self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[..5].copy_from_slice(&[b'O', b'K', b'S', 1, self.len]);
        bytes[5..].copy_from_slice(&self.id);
        bytes
    }

    /// Return the exact custom stable ID, or None for the built-in setting.
    pub fn custom_id(&self) -> Option<&str> {
        (self.len != 0).then(|| core::str::from_utf8(&self.id[..usize::from(self.len)])
            .expect("validated ASCII layout ID"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_id_roundtrip_and_canonical_shape() {
        let p = InstalledPreference::new(Some("fr-azerty")).unwrap();
        let bytes = p.encode();
        assert_eq!(&bytes[..14], b"OKS\x01\x09fr-azerty");
        assert_eq!(InstalledPreference::decode(&bytes).unwrap().custom_id(), Some("fr-azerty"));
        assert_eq!(InstalledPreference::decode(&InstalledPreference::new(None).unwrap().encode()).unwrap().custom_id(), None);
        for end in 0..bytes.len() {
            assert!(InstalledPreference::decode(&bytes[..end]).is_none());
        }
        for (index, replacement) in [(3, 2), (4, 33), (5, b'.'), (36, 1)] {
            let mut invalid = bytes;
            invalid[index] = replacement;
            assert!(InstalledPreference::decode(&invalid).is_none());
        }
        for bad in ["", "en", "ru", "../fr", "FR"] {
            assert!(InstalledPreference::new(Some(bad)).is_none());
        }
    }
}
