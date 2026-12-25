//! Borrowed UTF-8 translation catalogs for Orbita language pack tooling.
//! This module validates and reads catalog bytes; it does not install packs
//! or select a system language or keyboard layout.

/// Maximum size in bytes of a version-one catalog, including its header.
pub const MAX_BYTES: usize = 128 * 1024;
/// Maximum number of version-one resource keys.
pub const MAX_ENTRIES: usize = 1024;
/// First line identifying a version-one locale file.
pub const HEADER: &str = "orbita-language-v1";

/// Validate a canonical language, with optional script and region.
pub fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    if !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let script = |p: &str| {
        let b = p.as_bytes();
        b.len() == 4 && b[0].is_ascii_uppercase() && b[1..].iter().all(u8::is_ascii_lowercase)
    };
    let region = |p: &str| {
        (p.len() == 2 && p.bytes().all(|b| b.is_ascii_uppercase()))
            || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
    };
    match (parts.next(), parts.next(), parts.next()) {
        (None, None, None) => true,
        (Some(a), None, None) => script(a) || region(a),
        (Some(a), Some(b), None) => script(a) && region(b),
        _ => false,
    }
}

fn valid_key(key: &str) -> bool {
    key.len() <= 96 && key.split('.').all(|segment| {
        segment.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// Why a version-one catalog could not be accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogError {
    /// The input exceeded the byte or entry limit.
    TooLarge,
    /// The catalog bytes are not UTF-8.
    Encoding,
    /// The version header is missing or unsupported.
    Version,
    /// The locale tag is not in the supported canonical subset.
    Locale,
    /// No translation entry was supplied.
    Empty,
    /// This one-based line has an invalid key, separator or value.
    Entry(usize),
    /// This one-based line repeats or sorts before the preceding key.
    Order(usize),
}

/// A validated, read-only view of a translation catalog.
///
/// Borrows the input bytes and makes no heap allocation. Load and index
/// catalogs at setup or language-change time, not on each rendered frame.
#[derive(Clone, Copy, Debug)]
pub struct Catalog<'a> {
    locale: &'a str,
    entries: &'a str,
}

impl<'a> Catalog<'a> {
    /// Validate the header, locale and sorted key=value lines in bytes.
    ///
    /// Returns a borrowed catalog or a specific CatalogError. LF and CRLF
    /// are accepted. Values are nonblank literal text (no markup or escapes).
    /// Extra equals characters are part of the value.
    ///
    /// Example: parse the bytes of the catalog shipped with your app and
    /// use the returned catalog to look up an identifier such as menu.open.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, CatalogError> {
        if bytes.len() > MAX_BYTES {
            return Err(CatalogError::TooLarge);
        }
        let text = core::str::from_utf8(bytes).map_err(|_| CatalogError::Encoding)?;
        let (header, rest) = text.split_once('\n').ok_or(CatalogError::Version)?;
        if header.strip_suffix('\r').unwrap_or(header) != HEADER {
            return Err(CatalogError::Version);
        }
        let (locale, entries) = rest.split_once('\n').ok_or(CatalogError::Empty)?;
        let locale = locale.strip_suffix('\r').unwrap_or(locale);
        if !valid_tag(locale) {
            return Err(CatalogError::Locale);
        }
        if entries.is_empty() {
            return Err(CatalogError::Empty);
        }
        let mut previous = None;
        for (i, entry) in entries.lines().enumerate() {
            if i == MAX_ENTRIES {
                return Err(CatalogError::TooLarge);
            }
            let line = i + 3;
            let (key, value) = entry.split_once('=').ok_or(CatalogError::Entry(line))?;
            if !valid_key(key) || value.trim().is_empty() || value.chars().any(char::is_control) {
                return Err(CatalogError::Entry(line));
            }
            if previous.is_some_and(|p| key <= p) {
                return Err(CatalogError::Order(line));
            }
            previous = Some(key);
        }
        Ok(Self { locale, entries })
    }

    /// Return the canonical locale tag borrowed from this catalog.
    pub const fn locale(self) -> &'a str {
        self.locale
    }

    /// Iterate the validated key/value pairs in ascending key order.
    pub fn entries(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.entries.lines().filter_map(|line| line.split_once('='))
    }

    /// Find the case-sensitive key and return its literal value, or None.
    ///
    /// A miss can be passed to a parent catalog or app default. This
    /// allocation-free lookup is linear in the number of entries.
    pub fn get(self, key: &str) -> Option<&'a str> {
        for (entry, value) in self.entries() {
            match entry.cmp(key) {
                core::cmp::Ordering::Equal => return Some(value),
                core::cmp::Ordering::Greater => return None,
                core::cmp::Ordering::Less => (),
            }
        }
        None
    }
}
