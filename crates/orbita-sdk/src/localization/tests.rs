use super::*;
use alloc::format;
use alloc::string::String;
use core::fmt::Write;

#[test]
fn multiple_languages_and_literal_utf8() {
    let cases = [("ru", "Открыть"), ("de-DE", "Öffnen"), ("zh-Hant-TW", "開啟"), ("es-419", "Abrir")];
    for (tag, name) in cases {
        let input = format!("{HEADER}\r\n{tag}\r\nmenu.close=X\r\nmenu.open={name} = 1\r\n");
        let catalog = Catalog::parse(input.as_bytes()).unwrap();
        assert_eq!(catalog.locale(), tag);
        assert_eq!(catalog.get("menu.open"), Some(format!("{name} = 1").as_str()));
        assert_eq!(catalog.get("menu.unknown"), None);
        assert_eq!(catalog.get("bad"), None);
    }
}

#[test]
fn rejects_malformed_or_unordered_entries() {
    for (data, err) in [
        ("", CatalogError::Empty),
        ("a= \n", CatalogError::Entry(3)),
        ("a..b=hi\n", CatalogError::Entry(3)),
        ("a=\u{1b}str\n", CatalogError::Entry(3)),
        ("a=hey\rb\n", CatalogError::Entry(3)),
        ("a=1\na=2\n", CatalogError::Order(4)),
        ("b=1\na=2\n", CatalogError::Order(4)),
    ] {
        let input = format!("{HEADER}\nen\n{data}");
        assert_eq!(Catalog::parse(input.as_bytes()).unwrap_err(), err);
    }
    assert_eq!(Catalog::parse(b"orbita-language-v2\nen\nk=v\n").unwrap_err(), CatalogError::Version);
    assert_eq!(Catalog::parse(b"\xff").unwrap_err(), CatalogError::Encoding);
    for tag in ["EN", "en_US", "en-", "ru-ru", "x-private", "zh-TW-Hant"] {
        let input = format!("{HEADER}\n{tag}\na=b");
        assert_eq!(Catalog::parse(input.as_bytes()).unwrap_err(), CatalogError::Locale);
    }
}

#[test]
fn bounds_bytes_and_entries() {
    let mut input = String::from("orbita-language-v1\nen\n");
    for i in 0..MAX_ENTRIES {
        writeln!(input, "item{i:04}=v").unwrap();
    }
    assert!(Catalog::parse(input.as_bytes()).is_ok());
    writeln!(input, "overflow=v").unwrap();
    assert_eq!(Catalog::parse(input.as_bytes()).unwrap_err(), CatalogError::TooLarge);
    assert_eq!(Catalog::parse(&[b'x'; MAX_BYTES + 1]).unwrap_err(), CatalogError::TooLarge);
}
