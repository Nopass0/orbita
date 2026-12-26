//! Versioned metadata for installed layouts; no files or input are changed.

use super::valid_id;

/// Maximum number of custom layouts in one installation index.
pub const MAX_LAYOUTS: usize = 8;

const MAGIC: &[u8; 4] = b"OKI\x01";
const HEADER: usize = MAGIC.len() + 2;
const MAX_ID_LEN: usize = 32;
const MAX_RECORD: usize = HEADER + MAX_LAYOUTS * (1 + MAX_ID_LEN);

/// Validation failure in an installed layout index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstalledIndexError {
    /// The format version, record length or entry count is invalid.
    Shape,
    /// A custom ID is invalid UTF-8, syntactically invalid or reserved.
    Id,
    /// More than one entry has the same ID.
    Duplicate,
    /// The requested custom selection is not present.
    Selection,
}

/// Ordered, allocation-free view of up to [MAX_LAYOUTS] installed custom IDs.
///
/// A missing custom selection leaves the existing built-in preference active.
/// Parsing authenticates no files and installs nothing. Consumers must load
/// packs from their own trusted directory and compare the pack's internal ID.
#[derive(Debug, Eq, PartialEq)]
pub struct InstalledIndex<'a> {
    ids: [&'a str; MAX_LAYOUTS],
    len: usize,
    selected: Option<usize>,
}

impl<'a> InstalledIndex<'a> {
    /// Maximum byte length of a version-one record, including its header.
    pub const MAX_BYTES: usize = MAX_RECORD;

    /// Validate ordered custom IDs and an optional selected custom ID.
    /// Does not allocate or mutate the caller's slice.
    ///
    /// # Errors
    /// Invalid, built-in and duplicate IDs are rejected, as are unknown
    /// selections and lists larger than [MAX_LAYOUTS].
    pub fn new(ids: &[&'a str], selected: Option<&str>) -> Result<Self, InstalledIndexError> {
        if ids.len() > MAX_LAYOUTS {
            return Err(InstalledIndexError::Shape);
        }
        let mut index = Self {
            ids: [""; MAX_LAYOUTS],
            len: 0,
            selected: None,
        };
        for id in ids {
            index.push(id)?;
        }
        if let Some(id) = selected {
            index.selected = Some(
                index
                    .ids()
                    .iter()
                    .position(|entry| *entry == id)
                    .ok_or(InstalledIndexError::Selection)?,
            );
        }
        Ok(index)
    }

    /// Decode a complete version-one record from `bytes`, borrowing its IDs.
    ///
    /// # Errors
    /// Rejects unsupported versions, excess/trailing/truncated bytes, invalid
    /// IDs, duplicates, and a selection outside the ordered list.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, InstalledIndexError> {
        use InstalledIndexError::{Id, Selection, Shape};
        if bytes.len() > Self::MAX_BYTES {
            return Err(Shape);
        }
        let [b'O', b'K', b'I', 1, count, active, rest @ ..] = bytes else {
            return Err(Shape);
        };
        let count = usize::from(*count);
        let active = usize::from(*active);
        if count > MAX_LAYOUTS {
            return Err(Shape);
        }
        if active > count {
            return Err(Selection);
        }
        let mut index = Self {
            ids: [""; MAX_LAYOUTS],
            len: 0,
            selected: active.checked_sub(1),
        };
        let mut rest = rest;
        for _ in 0..count {
            let (&len, following) = rest.split_first().ok_or(Shape)?;
            let len = usize::from(len);
            if !(1..=MAX_ID_LEN).contains(&len) {
                return Err(Id);
            }
            let (id, following) = following.split_at_checked(len).ok_or(Shape)?;
            index.push(core::str::from_utf8(id).map_err(|_| Id)?)?;
            rest = following;
        }
        if !rest.is_empty() {
            return Err(Shape);
        }
        Ok(index)
    }

    /// Encode into a bounded buffer and return only the written prefix.
    ///
    /// ```
    /// use orbita_abi::keyboard_layout::installed::InstalledIndex;
    /// let index = InstalledIndex::new(&["fr-azerty", "es"], Some("es")).unwrap();
    /// let mut output = [0; InstalledIndex::MAX_BYTES];
    /// let restored = InstalledIndex::decode(index.encode(&mut output)).unwrap();
    /// assert_eq!(restored.selected(), Some("es"));
    /// ```
    pub fn encode<'out>(&self, output: &'out mut [u8; MAX_RECORD]) -> &'out [u8] {
        output[..4].copy_from_slice(MAGIC);
        output[4] = self.len as u8;
        output[5] = self.selected.map_or(0, |i| (i + 1) as u8);
        let mut cursor = HEADER;
        for &id in self.ids() {
            output[cursor] = id.len() as u8;
            let end = cursor + 1 + id.len();
            output[cursor + 1..end].copy_from_slice(id.as_bytes());
            cursor = end;
        }
        &output[..cursor]
    }

    /// Custom IDs in stored order, without empty placeholders.
    pub fn ids(&self) -> &[&'a str] {
        &self.ids[..self.len]
    }

    /// Selected custom ID or `None` to retain the built-in preference.
    pub fn selected(&self) -> Option<&'a str> {
        self.selected.map(|i| self.ids[i])
    }

    fn push(&mut self, id: &'a str) -> Result<(), InstalledIndexError> {
        if !valid_id(id) || matches!(id, "en" | "ru") {
            return Err(InstalledIndexError::Id);
        }
        if self.ids().contains(&id) {
            return Err(InstalledIndexError::Duplicate);
        }
        let slot = self
            .ids
            .get_mut(self.len)
            .ok_or(InstalledIndexError::Shape)?;
        *slot = id;
        self.len += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_round_trip_preserves_order_selection_and_fallback() {
        let mut bytes = [0xff; InstalledIndex::MAX_BYTES];
        let index = InstalledIndex::new(&["es", "fr-azerty"], Some("fr-azerty")).unwrap();
        let encoded = index.encode(&mut bytes);
        assert_eq!(encoded, b"OKI\x01\x02\x02\x02es\x09fr-azerty");
        let decoded = InstalledIndex::decode(encoded).unwrap();
        assert_eq!(decoded.ids(), &["es", "fr-azerty"]);
        assert_eq!(decoded.selected(), Some("fr-azerty"));
        let fallback = InstalledIndex::new(&[], None).unwrap();
        assert_eq!(fallback.encode(&mut bytes), b"OKI\x01\0\0");
        assert_eq!(
            InstalledIndex::decode(&bytes[..6]).unwrap().selected(),
            None
        );
    }

    #[test]
    fn rejects_bad_records_and_every_truncated_prefix() {
        let valid = b"OKI\x01\x02\x01\x02es\x02fr";
        for n in 0..valid.len() {
            assert!(InstalledIndex::decode(&valid[..n]).is_err());
        }
        for bad in [
            b"OKI\x02\0\0".as_slice(),
            b"OKI\x01\x09\0",
            b"OKI\x01\0\x01",
            b"OKI\x01\0\0\0",
            b"OKI\x01\x01\0\x02ru",
            b"OKI\x01\x01\0\x02\xffs",
            b"OKI\x01\x01\0\x03../",
            b"OKI\x01\x02\0\x02es\x02es",
            b"OKI\x01\x01\0\x00",
        ] {
            assert!(InstalledIndex::decode(bad).is_err());
        }
        assert_eq!(
            InstalledIndex::new(&["fr"], Some("es")),
            Err(InstalledIndexError::Selection)
        );
        assert_eq!(
            InstalledIndex::new(&["en"], None),
            Err(InstalledIndexError::Id)
        );
    }

    #[test]
    fn maximum_record_round_trips_and_rejects_overflow() {
        let mut bytes = [0; InstalledIndex::MAX_BYTES];
        let ids = [
            "a1111111111111111111111111111111",
            "b1111111111111111111111111111111",
            "c1111111111111111111111111111111",
            "d1111111111111111111111111111111",
            "e1111111111111111111111111111111",
            "f1111111111111111111111111111111",
            "g1111111111111111111111111111111",
            "h1111111111111111111111111111111",
        ];
        let index = InstalledIndex::new(&ids, Some(ids[7])).unwrap();
        assert_eq!(index.encode(&mut bytes).len(), InstalledIndex::MAX_BYTES);
        assert_eq!(InstalledIndex::decode(&bytes).unwrap(), index);
        let mut extra = [0; InstalledIndex::MAX_BYTES + 1];
        extra[..bytes.len()].copy_from_slice(&bytes);
        assert_eq!(
            InstalledIndex::decode(&extra),
            Err(InstalledIndexError::Shape)
        );
    }
}

/// Reserved system path of the installed-layout index.
pub const INSTALLED_INDEX_PATH: &str = "/etc/orbita-keyboard-installed.oki";
/// Only directory allowed for per-ID layout descriptors.
pub const INSTALLED_PACK_DIRECTORY: &str = "/etc/orbita-keyboards";
const SUFFIX: &str = ".orblayout";
const MAX_PATH: usize = INSTALLED_PACK_DIRECTORY.len() + 1 + MAX_ID_LEN + SUFFIX.len();

/// Fixed-buffer absolute path constructed from one validated custom ID.
pub struct InstalledPackPath {
    bytes: [u8; MAX_PATH],
    len: usize,
}

impl InstalledPackPath {
    /// Join the reserved directory, a valid custom ID and literal suffix.
    /// Returns [InstalledIndexError::Id] for built-ins or unsafe names.
    pub fn for_id(id: &str) -> Result<Self, InstalledIndexError> {
        if !valid_id(id) || matches!(id, "en" | "ru") {
            return Err(InstalledIndexError::Id);
        }
        let mut bytes = [0; MAX_PATH];
        let mut len = 0;
        for part in [INSTALLED_PACK_DIRECTORY, "/", id, SUFFIX] {
            bytes[len..len + part.len()].copy_from_slice(part.as_bytes());
            len += part.len();
        }
        Ok(Self { bytes, len })
    }

    /// Borrow the complete UTF-8 path. The builder only writes ASCII.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).expect("validated ASCII layout path")
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn builds_only_reserved_absolute_paths() {
        let widest = "a1111111111111111111111111111111";
        let path = InstalledPackPath::for_id(widest).unwrap();
        assert_eq!(path.as_str().len(), MAX_PATH);
        assert_eq!(path.as_str(), "/etc/orbita-keyboards/a1111111111111111111111111111111.orblayout");
        for invalid in ["ru", "en", "", "../x", "fr//de", "full.width", "FR", "é", "a--b"] {
            assert!(matches!(InstalledPackPath::for_id(invalid), Err(InstalledIndexError::Id)));
        }
    }
}
