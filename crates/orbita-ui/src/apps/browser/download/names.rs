//! A URL supplies a hint, never a path. Rebuild a short portable leaf
//! from a restricted ASCII package identifier and a fixed suffix, only
//! after matching the archive signature. No installer uses this path.
use alloc::{format, string::String};

#[derive(Clone, Copy)]
pub(in crate::apps::browser) struct ArchiveName<'a> {
    stem: &'a str,
    suffix: &'static str,
}

pub(super) fn zip(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06")
}

pub(super) fn gzip(data: &[u8]) -> bool {
    data.len() >= 10 && data.starts_with(&[31, 139, 8]) && data[3] & 0xe0 == 0
}

fn portable(stem: &str) -> bool {
    if stem.is_empty()
        || stem.len() > 108
        || !stem.as_bytes()[0].is_ascii_alphanumeric()
        || stem.ends_with('.')
        || stem.contains("..")
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
    {
        return false;
    }
    let first = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    !matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(first.len() == 4
            && first.as_bytes()[3].is_ascii_digit()
            && (first.starts_with("LPT") || first.starts_with("COM")))
}

impl<'a> ArchiveName<'a> {
    pub(in crate::apps::browser) fn parse(label: &'a str, bytes: &[u8]) -> Option<Self> {
        if label.len() > 116 {
            return None;
        }
        let (name, suffix) = if zip(bytes) {
            let (stem, ext) = label.rsplit_once('.')?;
            (
                stem,
                if ext.eq_ignore_ascii_case("whl") {
                    "whl"
                } else if ext.eq_ignore_ascii_case("zip") {
                    "zip"
                } else {
                    return None;
                },
            )
        } else if gzip(bytes) {
            let (prefix, ext) = label.rsplit_once('.')?;
            if ext.eq_ignore_ascii_case("tgz") {
                (prefix, "tar.gz")
            } else if ext.eq_ignore_ascii_case("gz") {
                match prefix.rsplit_once('.') {
                    Some((base, tar)) if tar.eq_ignore_ascii_case("tar") => (base, "tar.gz"),
                    _ => (prefix, "gz"),
                }
            } else {
                return None;
            }
        } else {
            return None;
        };
        portable(name).then_some(Self { stem: name, suffix })
    }

    pub(super) fn matches(self, ext: &str) -> bool {
        self.suffix == ext
    }

    pub(in crate::apps::browser) fn leaf(self, previous: usize) -> String {
        if previous == 0 {
            format!("{}.{}", self.stem, self.suffix)
        } else {
            format!("{} ({}).{}", self.stem, previous, self.suffix)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEEL: &[u8] = b"PK\x03\x04package";
    const COMPRESSED: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn package_name_and_compound_extension_survive_but_not_the_url() {
        let package = ArchiveName::parse("pip-25.3-py3-none-any.whl", WHEEL).unwrap();
        assert_eq!(package.leaf(0), "pip-25.3-py3-none-any.whl");
        for file in ["requests-2.34.2.tar.gz", "requests-2.34.2.TGZ"] {
            let archive = ArchiveName::parse(file, COMPRESSED).unwrap();
            assert_eq!(archive.leaf(1), "requests-2.34.2 (1).tar.gz");
        }
        assert!(ArchiveName::parse("fake.whl", COMPRESSED).is_none());
        assert!(ArchiveName::parse("fake.gz", WHEEL).is_none());
        assert!(ArchiveName::parse("fake.zip", b"<html>hello</html>").is_none());
    }

    #[test]
    fn only_portable_leaf_names_with_passive_archive_types_are_allowed() {
        for label in [
            ".x.zip",
            "../x.zip",
            "..zip",
            "a..b.whl",
            "a/.zip",
            "a\\b.zip",
            "C:x.zip",
            "x y.zip",
            "a?b.zip",
            "a%2fb.zip",
            "a\n.zip",
            "a\u{202e}zip.zip",
            "aux.whl",
            "cOn.info.zip",
            "lpt1.zip",
            "COM9.zip",
            "PRN.zip",
            "Nul.zip",
            "a.apk",
            "a.exe",
            "a.cmd",
            "a.json",
            "a.py",
            "a.zip.exe",
            "a.orbpkg",
            "a.sh",
            "a.html",
        ] {
            assert!(ArchiveName::parse(label, WHEEL).is_none(), "{label}");
        }
        assert!(ArchiveName::parse(&format!("{}.whl", "a".repeat(109)), WHEEL).is_none());
    }
}
