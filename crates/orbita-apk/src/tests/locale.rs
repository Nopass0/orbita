//! Verify both AAPT2 resources and immutable review language selection.
use super::*;

#[test]
fn android_language_is_resolved_per_string_for_labels_layout_and_dex() {
    for (tag, name, heading, hint, hidden) in [
        (
            "en-GB",
            "Word count",
            "Word counter",
            "Enter a phrase",
            "Text hidden",
        ),
        (
            "en-US",
            "Word count",
            "Word counter",
            "Enter text",
            "Text hidden",
        ),
        (
            "de-DE",
            "Wortzahl",
            "Wortzähler",
            "Text eingeben",
            "Text ausgeblendet",
        ),
        (
            "de",
            "Wortzahl",
            "Wortzähler",
            "Text eingeben",
            "Text ausgeblendet",
        ),
        (
            "fr",
            "Words",
            "Счётчик слов",
            "Введите текст",
            "Текст скрыт",
        ),
    ] {
        assert!(supported_language(tag));
        let metadata = Info::inspect_language(WORDS, tag).unwrap();
        assert_eq!(metadata.label, name);
        let package = Package::inspect(WORDS.to_vec())
            .unwrap()
            .with_language("de")
            .with_language(tag);
        assert_eq!(package.info(), &metadata);
        let mut activity = package.launch().unwrap();
        assert_eq!(activity.views()[0].text, heading);
        assert_eq!(activity.views()[1].input.as_ref().unwrap().hint, hint);
        activity.replace_text(1, "Два слова").unwrap();
        activity.click(4).unwrap();
        activity.click(3).unwrap();
        assert_eq!(activity.views()[7].text, "2");
        assert_eq!(activity.views()[9].text, hidden);
    }
    for unsupported in [
        "", "en-us", "DE", "EN-us", "de-BY-x", "lati", "de/DE", "en-", "ru\u{0}",
    ] {
        assert!(!supported_language(unsupported));
    }
}

#[test]
fn android_unsupported_or_ambiguous_translation_tables_cannot_change_the_review() {
    let archive = Archive::open(WORDS).unwrap();
    let part = |name| archive.extract(name, 65536).unwrap().unwrap();
    let layout = part("res/layout/main.xml");
    let manifest = part("AndroidManifest.xml");
    let table = part("resources.arsc");
    let dex = part("classes.dex");
    let reject = |altered: &[u8]| {
        let apk = Package::inspect(zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", &dex),
            ("resources.arsc", altered),
            ("res/layout/main.xml", &layout),
        ]))
        .unwrap()
        .with_language("en-GB");
        assert_eq!(apk.info().id, "dev.orbita.words");
        assert_eq!(apk.compatible(), Err(Error::Resources));
        assert!(matches!(apk.launch(), Err(Error::Resources)));
    };
    let tag = table.windows(4).position(|b| b == b"enGB").unwrap();
    for locale in [
        b"en\0\0",
        b"\0\0\0\0",
        b"\0\0GB",
        b"enGb",
        b"ENGb",
        b"enG\0",
    ] {
        let mut corrupted = table.clone();
        corrupted[tag..tag + 4].copy_from_slice(locale);
        reject(&corrupted);
    }
    let mut qualifier = table.clone();
    qualifier[tag + 4] = 1;
    reject(&qualifier);
    // en-GB has one translated key. Replacing that index with another
    // valid key from the same APK must fail even when the offsets fit.
    let mut wrong_key = table.clone();
    let at = wrong_key.len() - 12;
    wrong_key[at] ^= 1;
    reject(&wrong_key);
}
