//! Two-letter language and optional territory from ResTable_config.
//! Only translated string values can vary. Paths, identifiers, layout
//! structure and all other Android qualifiers stay in the default table.
use super::*;

const MAX_TRANSLATIONS: usize = 1024;
const MAX_TRANSLATED_BYTES: usize = 128 * 1024;
pub(super) const MAX_VARIANTS: usize = 16;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Locale([u8; 4]);

impl Locale {
    /// Read the bytes following sizeof(ResTable_config). AAPT2 stores
    /// MCC/MNC before language[2] and country[2], then other qualifiers.
    pub(super) fn configuration(data: &[u8]) -> Result<Self> {
        if data.iter().all(|&b| b == 0) {
            return Ok(Self::default());
        }
        if data.len() < 8
            || data[..4].iter().chain(&data[8..]).any(|&b| b != 0)
            || !data[4..6].iter().all(u8::is_ascii_lowercase)
            || !(data[6..8] == [0; 2] || data[6..8].iter().all(u8::is_ascii_uppercase))
        {
            return Err(Bad);
        }
        Ok(Self([data[4], data[5], data[6], data[7]]))
    }

    pub(super) fn parse(tag: &str) -> Option<Self> {
        match tag.as_bytes() {
            [a, b] if a.is_ascii_lowercase() && b.is_ascii_lowercase() => {
                Some(Self([*a, *b, 0, 0]))
            }
            [a, b, b'-', x, y]
                if a.is_ascii_lowercase()
                    && b.is_ascii_lowercase()
                    && x.is_ascii_uppercase()
                    && y.is_ascii_uppercase() =>
            {
                Some(Self([*a, *b, *x, *y]))
            }
            _ => None,
        }
    }

    fn language(self) -> Self {
        Self([self.0[0], self.0[1], 0, 0])
    }
}

#[derive(Default)]
pub(super) struct Translations {
    values: BTreeMap<(Locale, u16), String>,
    selected: Locale,
    bytes: usize,
}

impl Translations {
    pub(super) fn insert(&mut self, locale: Locale, index: u16, text: &str) -> Result<()> {
        if self.values.len() >= MAX_TRANSLATIONS || self.bytes + text.len() > MAX_TRANSLATED_BYTES {
            return Err(Error::Limit);
        }
        if !text.is_empty() && !xml::visible(text, 512) {
            return Err(Bad);
        }
        if self
            .values
            .insert((locale, index), String::from(text))
            .is_some()
        {
            return Err(Bad);
        }
        self.bytes += text.len();
        Ok(())
    }

    pub(super) fn select(&mut self, tag: &str) {
        self.selected = Locale::parse(tag).unwrap_or_default();
    }

    pub(super) fn text(&self, index: u16) -> Option<&str> {
        let locale = self.selected;
        if locale == Locale::default() {
            return None;
        }
        self.values
            .get(&(locale, index))
            .or_else(|| {
                let language = locale.language();
                (locale != language)
                    .then(|| self.values.get(&(language, index)))
                    .flatten()
            })
            .map(String::as_str)
    }
}
