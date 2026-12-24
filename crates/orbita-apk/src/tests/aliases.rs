use super::*;

const ALIAS: &[u8] = include_bytes!("../../tests/counter/Counter-alias.apk");

#[test]
fn aapt2_alias_supplies_the_label_and_icon_but_dex_uses_only_the_real_class() {
    let apk = Package::inspect(ALIAS.to_vec()).unwrap();
    assert_eq!(apk.info().label, "Clicks");
    assert_eq!(
        apk.info().launcher_alias.as_deref(),
        Some("dev.orbita.counter.Launcher")
    );
    assert_eq!(
        apk.info().launcher.as_deref(),
        Some("dev.orbita.counter.CounterActivity")
    );
    assert_eq!(
        apk.info().activities,
        ["dev.orbita.counter.CounterActivity"]
    );
    assert_eq!(apk.info().components.len(), 2);
    assert_eq!(apk.compatible(), Ok(()));
    let icon = apk.icon().unwrap();
    assert!(icon.starts_with(b"\x89PNG\r\n\x1a\n"));
    let shortcut = Shortcut::inspect(ALIAS, "dev.orbita.counter", "en").unwrap();
    assert_eq!(shortcut.label, "Clicks");
    assert_eq!(shortcut.png.as_deref(), Some(icon));
    let mut app = apk.launch().unwrap();
    assert_eq!(app.views()[1].text, "20");
    app.click(2).unwrap();
    assert_eq!(app.views()[1].text, "27");
}

#[test]
fn a_missing_or_oversized_alias_picture_does_not_replace_the_snapshot() {
    let original = Archive::open(ALIAS).unwrap();
    let read = |name| original.extract(name, 65536).unwrap().unwrap();
    let manifest = read("AndroidManifest.xml");
    let resources = read("resources.arsc");
    let dex = read("classes.dex");
    let image = original.names().find(|n| n.ends_with(".png")).unwrap();
    for replacement in [
        None,
        Some(b"bogus".to_vec()),
        Some(alloc::vec![0;160*1024+1]),
    ] {
        let mut entries = alloc::vec![
            ("AndroidManifest.xml", manifest.as_slice()),
            ("resources.arsc", resources.as_slice()),
            ("classes.dex", dex.as_slice())
        ];
        if let Some(data) = replacement.as_deref() {
            entries.push((image, data))
        }
        let apk = Package::inspect(zip(&entries)).unwrap();
        assert_eq!(apk.compatible(), Ok(()));
        assert!(apk.icon().is_none());
        assert_eq!(apk.info().label, "Clicks");
    }
}

#[test]
fn isolated_manifest_never_claims_to_have_seen_archive_members() {
    let zip = Archive::open(ALIAS).unwrap();
    let manifest = zip.extract("AndroidManifest.xml", 65536).unwrap().unwrap();
    let parsed = Info::manifest(&manifest).unwrap();
    let actual = Info::metadata(ALIAS).unwrap();
    assert_eq!(parsed.id, actual.id);
    assert_eq!(parsed.launcher, actual.launcher);
    assert_eq!(parsed.launcher_alias, actual.launcher_alias);
    assert_eq!(parsed.label, actual.label);
    assert_eq!(parsed.activities, actual.activities);
    assert_eq!(parsed.components, actual.components);
    assert_eq!(parsed.dex_files, 0);
    assert!(parsed.abis.is_empty() && parsed.diagnostics.is_empty());
    assert!(Info::manifest(ALIAS).is_err());
    assert_eq!(
        Info::manifest(&alloc::vec![0;256*1024+1]),
        Err(Error::Limit)
    );
}
