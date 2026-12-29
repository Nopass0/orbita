use super::*;
use crate::Package;
const PANEL: u32 = 0x7f02_0000;
const PREFS: &[u8] = include_bytes!("../../../tests/prefs/Prefs.apk");

#[test]
fn preference_screen_verifies_typed_selections_without_writing_private_files() {
    let pkg = Package::inspect(PREFS.to_vec()).unwrap();
    pkg.installable().unwrap();
    assert!(pkg.uses_preferences());
    let mut prefs = Preferences::default();
    let mut screen = pkg.preference_screen(PANEL, &prefs).unwrap();
    assert_eq!(screen.items().len(), 3);
    assert_eq!(
        screen.find_preference("font").unwrap().summary(),
        Some("Medium")
    );
    assert_eq!(screen.select("font", 1), Ok("large"));
    assert!(screen.select("font", 2).is_err());
    assert!(screen.select("margins", 0).is_err());
    assert!(screen.set_checked("font", false).is_err());
    assert_eq!(
        screen.find_preference("font").unwrap().summary(),
        Some("Large")
    );
    screen.set_checked("margins", false).unwrap();
    assert!(prefs.data.is_empty() && !prefs.dirty);
    let fresh = pkg.preference_screen(PANEL, &prefs).unwrap();
    assert_eq!(
        fresh.find_preference("font").unwrap().summary(),
        Some("Medium")
    );
    assert_eq!(
        fresh.find_preference("margins").unwrap().kind,
        PreferenceKind::CheckBox(true)
    );
    let key = || ("dev.orbita.prefs_preferences".into(), "font".into());
    for wrong in [Scalar::Flag(true), Scalar::Text("Large".into())] {
        prefs.data.insert(key(), wrong);
        assert!(pkg.preference_screen(PANEL, &prefs).is_err());
    }
    prefs.data.insert(key(), Scalar::Text("large".into()));
    assert_eq!(
        pkg.preference_screen(PANEL, &prefs)
            .unwrap()
            .find_preference("font")
            .unwrap()
            .summary(),
        Some("Large")
    );
    assert!(pkg.preference_screen(0x7f01_0000, &prefs).is_err());
}

#[cfg(feature = "storage")]
#[test]
fn preference_screen_rejects_another_signed_package_snapshot() {
    use crate::storage;
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        8192,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let pkg = Package::inspect(PREFS.to_vec()).unwrap();
    let other =
        Package::inspect(include_bytes!("../../../tests/defaults/Defaults.apk").to_vec()).unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    storage::install(&mut fs, &other).unwrap();
    let foreign = storage::preferences(&fs, &other).unwrap();
    assert!(matches!(
        pkg.preference_screen(PANEL, &foreign),
        Err(Error::Changed)
    ));
    assert!(
        pkg.preference_screen(PANEL, &storage::preferences(&fs, &pkg).unwrap())
            .is_ok()
    );
}

#[test]
fn preference_screen_rejects_duplicate_keys_hooks_and_mismatched_arrays() {
    let pkg = Package::inspect(PREFS.to_vec()).unwrap();
    let r = &pkg.program.as_ref().unwrap().resources;
    let mut screen = Screen {
        res: r,
        prefs: &Preferences::default(),
        store: "local".into(),
        rows: PreferenceScreen(Vec::new()),
    };
    let entry = || {
        Attrs(BTreeMap::from([
            ("title", Value::String("List")),
            ("key", Value::String("theme")),
            ("entries", Value::Reference(0x7f01_0000)),
            ("entryValues", Value::Reference(0x7f01_0001)),
        ]))
    };
    assert!(!Screen::accepts_type("defaultValue", 0x10));
    for (key, value) in [
        ("key", Value::String("../store")),
        ("onClick", Value::String("start")),
        ("fragment", Value::String("com.example.Action")),
        ("entries", Value::Reference(0x0101_0000)),
        ("entryValues", Value::Reference(PANEL)),
        ("defaultValue", Value::String("Large")),
        ("summary", Value::String("%d")),
    ] {
        let mut attrs = entry();
        attrs.0.insert(key, value);
        assert!(
            screen
                .enter("PreferenceCategory", "ListPreference", attrs, 2)
                .is_err()
        );
    }
    assert!(
        screen
            .enter("PreferenceScreen", "ListPreference", entry(), 1)
            .is_err()
    );
    assert!(
        screen
            .enter("PreferenceCategory", "intent", entry(), 2)
            .is_err()
    );
    screen
        .enter("PreferenceCategory", "ListPreference", entry(), 2)
        .unwrap();
    assert!(
        screen
            .enter("PreferenceCategory", "ListPreference", entry(), 2)
            .is_err()
    );
}

// Called only after checking the original APK and signing certificate digests.
pub(in crate::resources) fn textviewer(zip: &Archive<'_>, pkg: &Package, mut r: Resources) {
    const SETTINGS: u32 = 0x7f0b_0002;
    const THEME: &str = "pref_textviewer_theme";
    const SIZE: &str = "pref_textviewer_font_size";
    const HIDE: &str = "pref_textviewer_hide_toolbar_when_scrolling";
    let mut prefs = Preferences::default();
    assert!(matches!(
        pkg.preference_screen(SETTINGS, &prefs),
        Err(Error::Framework)
    ));
    let package = &pkg.info().id;
    assert_eq!(r.xml_files[&SETTINGS], "res/1M.xml");
    for id in [SETTINGS - 2, SETTINGS - 1, 0x7f06_0000] {
        assert!(r.preference_screen(zip, id, package, &prefs).is_err());
    }
    let mut screen = r.preference_screen(zip, SETTINGS, package, &prefs).unwrap();
    assert_eq!(screen.items().len(), 9);
    assert_eq!(screen.find_preference(THEME).unwrap().summary(), Some(""));
    assert_eq!(screen.select(THEME, 2), Ok("light"));
    assert_eq!(
        screen.find_preference(THEME).unwrap().summary(),
        Some("Light")
    );
    assert_eq!(screen.select(SIZE, 2), Ok("18"));
    assert_eq!(
        screen.find_preference(HIDE).unwrap().kind,
        PreferenceKind::CheckBox(true)
    );
    assert!(!screen.remove_preference("pref_textviewer", "about_license"));
    assert!(screen.remove_preference("pref_textviewer", HIDE));
    assert!(screen.find_preference(HIDE).is_none());
    assert_eq!(
        screen.find_preference("about_license").unwrap().summary(),
        Some("MIT")
    );
    assert!(
        screen
            .find_preference("about_version")
            .unwrap()
            .summary()
            .unwrap()
            .contains("%1$s")
    );
    screen
        .set_summary("about_version", &pkg.info().version)
        .unwrap();
    assert_eq!(
        screen.find_preference("about_version").unwrap().summary(),
        Some(pkg.info().version.as_str())
    );
    assert!(prefs.data.is_empty());
    let store = preferences::default_name(package).unwrap();
    prefs
        .data
        .insert((store.clone(), THEME.into()), Scalar::Text("light".into()));
    prefs.data.insert((store, HIDE.into()), Scalar::Flag(false));
    r.select_language("ja-JP");
    let mut localized = r.preference_screen(zip, SETTINGS, package, &prefs).unwrap();
    assert_eq!(localized.find_preference(THEME).unwrap().title, "テーマ");
    assert_eq!(
        localized.find_preference(THEME).unwrap().summary(),
        Some("ライト")
    );
    assert_eq!(
        localized.find_preference(HIDE).unwrap().kind,
        PreferenceKind::CheckBox(false)
    );
    assert_eq!(localized.select(SIZE, 2), Ok("18"));
    assert_eq!(
        localized.find_preference(SIZE).unwrap().summary(),
        Some("普通")
    );
}
