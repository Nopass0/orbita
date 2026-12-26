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
fn preview_uses_only_manifest_bound_resources_and_never_upgrades_the_package() {
    let preview = Info::preview(ALIAS).unwrap();
    let actual = Package::inspect(ALIAS.to_vec()).unwrap();
    assert_eq!(preview.preview_png.as_deref(), actual.icon());
    assert!(actual.info().preview_png.is_none());
    assert!(Info::metadata(ALIAS).unwrap().preview_png.is_none());

    let archive = Archive::open(ALIAS).unwrap();
    let extract = |n| archive.extract(n, 65536).unwrap().unwrap();
    let manifest = extract("AndroidManifest.xml");
    let path = archive.names().find(|n| n.ends_with(".png")).unwrap();
    let png = extract(path);
    let table = extract("resources.arsc");
    let check = |table: &[u8], image: &[u8]| {
        let data = zip(&[
            ("AndroidManifest.xml", &manifest),
            ("resources.arsc", table),
            (path, image),
            ("res/other.png", &png),
        ]);
        let info = Info::preview(&data).unwrap();
        assert_eq!(info.id, preview.id);
        assert!(info.preview_png.is_none());
    };
    check(&table, b"bad image");
    check(&table, &alloc::vec![0; 160 * 1024 + 1]);
    for end in [0, 1, 7, 12, table.len() - 1] {
        check(&table[..end], &png);
    }
    let mut other = table;
    let strings_len = u32::from_le_bytes(other[16..20].try_into().unwrap()) as usize;
    other[12 + strings_len + 12] ^= 1; // UTF-16 package name
    check(&other, &png);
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

const ADAPTIVE: &[u8] = include_bytes!("../../tests/counter/Counter-adaptive.apk");

#[test]
fn adaptive_icon_uses_a_resource_color_and_a_bounded_foreground_in_both_views() {
    let app = Package::inspect(ADAPTIVE.to_vec()).unwrap();
    app.installable().unwrap();
    let shortcut = Shortcut::inspect(ADAPTIVE, "dev.orbita.counter", "en").unwrap();
    assert_eq!(shortcut.icon_background, Some(0xffe4efff));
    assert_eq!(shortcut.icon_background, app.icon_background());
    assert_eq!(app.icon(), shortcut.png.as_deref());
    assert!(app.icon().unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(app.launch().unwrap().views()[1].text, "20");
    assert!(
        Package::inspect(ALIAS.to_vec())
            .unwrap()
            .icon_background()
            .is_none()
    );
}

#[test]
fn adaptive_icon_cannot_read_another_resource_type_or_replace_legacy_art() {
    let archive = Archive::open(ADAPTIVE).unwrap();
    let read = |name| archive.extract(name, 65536).unwrap().unwrap();
    let manifest = read("AndroidManifest.xml");
    let table = read("resources.arsc");
    let dex = read("classes.dex");
    let launcher = "res/drawable-xhdpi-v4/launcher.png";
    let fallback = read(launcher);
    let fg = "res/drawable-xhdpi-v4/foreground.png";
    let xml = "res/drawable-anydpi-v26/launcher.xml";
    let bytes = read(xml);
    let mut outside = bytes.clone();
    let location = outside
        .windows(4)
        .position(|w| w == 0x7f02_0000u32.to_le_bytes())
        .unwrap();
    outside[location..location + 4].copy_from_slice(&0x7f01_0000u32.to_le_bytes());
    let mut bad_layer = bytes.clone();
    bad_layer.truncate(bytes.len() - 1);
    for (data, image) in [
        (outside.as_slice(), fallback.as_slice()),
        (&bad_layer[..], &fallback[..]),
        (&bytes[..], b"invalid".as_slice()),
    ] {
        let apk = Package::inspect(zip(&[
            ("AndroidManifest.xml", &manifest),
            ("resources.arsc", &table),
            ("classes.dex", &dex),
            (xml, data),
            (fg, image),
            (launcher, &fallback),
        ]))
        .unwrap();
        assert_eq!(apk.info().id, "dev.orbita.counter");
        assert_eq!(apk.icon_background(), None);
        assert_eq!(apk.icon(), Some(fallback.as_slice()));
        assert!(apk.installable().is_err());
    }
}
