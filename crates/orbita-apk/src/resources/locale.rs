//! ISO language, optional script and territory from ResTable_config.
//! Only string values vary by language. Size and orientation are checked
//! separately for layout XML and never affect translated string identities.
use super::*;

const MAX_TRANSLATIONS: usize = 1024;
const MAX_TRANSLATED_BYTES: usize = 128 * 1024;
pub(super) const MAX_VARIANTS: usize = 16;

// Independent of the small density/layout variant bound. All languages
// still share MAX_TRANSLATIONS, MAX_TRANSLATED_BYTES and the APK budget.
pub(super) const MAX_LANGUAGES: usize = 128;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Locale {
    language: [u8; 3],
    script: [u8; 4],
    region: [u8; 2],
}

fn script_tag(s: &[u8]) -> bool {
    s.len() == 4 && s[0].is_ascii_uppercase() && s[1..].iter().all(u8::is_ascii_lowercase)
}

impl Locale {
    /// Read the bytes following sizeof(ResTable_config). The high bit
    /// denotes three packed 5-bit alphabet positions, in AAPT order.
    pub(super) fn configuration(data: &[u8]) -> Result<Self> {
        if data.iter().all(|&b| b == 0) {
            return Ok(Self::default());
        }
        if data.len() < 8
            || data
                .iter()
                .enumerate()
                .any(|(i, &b)| b != 0 && !matches!(i, 4..=7 | 32..=35))
        {
            return Err(Bad);
        }
        let mut locale = Self::default();
        let (a, b) = (data[4], data[5]);
        if a & 0x80 != 0 {
            let codes = [b & 31, (b >> 5) | ((a & 3) << 3), (a >> 2) & 31];
            if codes.iter().any(|&n| n >= 26) {
                return Err(Bad);
            }
            locale.language = codes.map(|c| b'a' + c);
        } else if a.is_ascii_lowercase() && b.is_ascii_lowercase() {
            locale.language = [a, b, 0];
        } else {
            return Err(Bad);
        }
        if data[6..8] != [0, 0] {
            if !data[6..8].iter().all(u8::is_ascii_uppercase) {
                return Err(Bad);
            }
            locale.region.copy_from_slice(&data[6..8]);
        }
        if data
            .get(32..)
            .is_some_and(|script| script.iter().any(|&b| b != 0))
        {
            let script = data.get(32..36).ok_or(Bad)?;
            if !script_tag(script) {
                return Err(Bad);
            }
            locale.script.copy_from_slice(script);
        }
        Ok(locale)
    }

    pub(super) fn parse(tag: &str) -> Option<Self> {
        let mut parts = tag.as_bytes().split(|c| *c == b'-');
        let language = parts.next()?;
        if !(2..=3).contains(&language.len()) || !language.iter().all(u8::is_ascii_lowercase) {
            return None;
        }
        let mut locale = Self::default();
        locale.language[..language.len()].copy_from_slice(language);
        let mut rest = parts.next();
        if let Some(script) = rest.filter(|part| script_tag(part)) {
            locale.script.copy_from_slice(script);
            rest = parts.next();
        }
        if let Some(region) = rest {
            if region.len() != 2 || !region.iter().all(u8::is_ascii_uppercase) {
                return None;
            }
            locale.region.copy_from_slice(region);
        }
        parts.next().is_none().then_some(locale)
    }

    fn language(self) -> Self {
        Self {
            language: self.language,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(super) struct Translations {
    values: BTreeMap<(Locale, u16), String>,
    selected: Locale,
    bytes: usize,
}

impl Translations {
    pub(super) fn selected_parts(&self) -> (&str, &str, &str) {
        fn ascii(bytes: &[u8]) -> &str {
            core::str::from_utf8(bytes)
                .unwrap_or_default()
                .trim_end_matches('\0')
        }
        (
            ascii(&self.selected.language),
            ascii(&self.selected.script),
            ascii(&self.selected.region),
        )
    }

    pub(super) fn insert(&mut self, locale: Locale, index: u16, text: &str) -> Result<()> {
        if self.values.len() >= MAX_TRANSLATIONS || self.bytes + text.len() > MAX_TRANSLATED_BYTES {
            return Err(Error::Limit);
        }
        if !label(text) {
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
                let script = Locale {
                    region: [0; 2],
                    ..locale
                };
                (script != locale && script.script != [0; 4])
                    .then(|| self.values.get(&(script, index)))
                    .flatten()
            })
            .or_else(|| {
                let language = locale.language();
                (locale != language)
                    .then(|| self.values.get(&(language, index)))
                    .flatten()
            })
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_language_and_script_are_distinct_and_bounded() {
        let mut cfg = [0; 60];
        cfg[4..6].copy_from_slice(&[0xad, 0x05]);
        assert!(Locale::configuration(&cfg).unwrap() == Locale::parse("fil").unwrap());
        cfg[4..6].copy_from_slice(b"sr");
        cfg[32..36].copy_from_slice(b"Latn");
        let latin = Locale::configuration(&cfg).unwrap();
        assert!(latin == Locale::parse("sr-Latn").unwrap());
        let mut texts = Translations::default();
        texts
            .insert(Locale::parse("sr").unwrap(), 0, "Фотографија")
            .unwrap();
        texts.insert(latin, 0, "Fotografija").unwrap();
        texts.select("sr-Latn-RS");
        assert_eq!(texts.text(0), Some("Fotografija"));
        texts.select("sr-Cyrl-RS");
        assert_eq!(texts.text(0), Some("Фотографија"));
        for tag in [
            "sr-latn",
            "sr-LATN",
            "fil-",
            "sr-Latn-rs",
            "en-US-G",
            "abcd",
        ] {
            assert!(Locale::parse(tag).is_none());
        }
        for (i, c) in [(32, b'l'), (34, b'T'), (5, 0xff), (35, 0), (36, 1)] {
            let mut bad = cfg;
            bad[i] = c;
            assert!(Locale::configuration(&bad).is_err());
        }
        cfg[4..6].copy_from_slice(&[0xff, 0xff]);
        assert!(Locale::configuration(&cfg).is_err());
    }
}
