use super::*;

// One complex entry, no parent, one typed literal string.
const ONE: [u8; 28] = [
    16, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 8, 0, 0, 3, 0, 0, 0, 0,
];

const FIRST: u32 = 0x7f01_0000;

fn add(r: &mut Resources, offsets: &[u8], body: &[u8], locale: Locale) -> Result<()> {
    read(
        offsets,
        body,
        1,
        locale,
        &["tones".into(), "other".into()],
        &["Dark".into(), "ダーク".into()],
        r,
    )
}

#[test]
fn string_array_checks_map_kind_bounds_and_exact_coverage() {
    let parse = |offsets: &[u8], body: &[u8]| {
        add(&mut Resources::default(), offsets, body, Locale::default())
    };
    assert_eq!(parse(&[0; 4], &ONE), Ok(()));
    for (i, byte) in [
        (0, 8),
        (2, 0),
        (2, 9),
        (4, 2),
        (8, 1),
        (12, 0),
        (12, 17),
        (16, 2),
        (19, 0),
        (20, 7),
        (22, 1),
        (23, 1),
        (23, 0x10),
        (24, 2),
    ] {
        let mut body = ONE;
        body[i] = byte;
        assert!(parse(&[0; 4], &body).is_err(), "accepted byte {i} = {byte}");
    }
    for end in 0..ONE.len() {
        assert!(parse(&[0; 4], &ONE[..end]).is_err());
    }
    assert!(parse(&[0; 3], &ONE).is_err());
    assert!(parse(&[0; 8], &ONE).is_err());
    assert!(parse(&[4, 0, 0, 0], &ONE).is_err());
    assert!(parse(&[0xff; 4], &ONE).is_err());
    assert!(parse(&[0; 4], &ONE.repeat(2)).is_err());
    assert!(parse(&[0, 0, 0, 0, 28, 0, 0, 0], &ONE.repeat(2)).is_err());
    let mut empty = ONE;
    empty[12] = 0;
    assert_eq!(parse(&[0; 4], &empty[..16]), Ok(()));
}

#[test]
fn string_array_translations_require_the_same_key_shape_and_default() {
    let mut r = Resources::default();
    let ja = Locale::parse("ja").unwrap();
    let mut translated = ONE;
    translated[24] = 1;
    assert!(add(&mut r, &[0; 4], &translated, ja).is_err());
    add(&mut r, &[0; 4], &ONE, Locale::default()).unwrap();
    assert!(r.reference(FIRST).is_err());
    let slots = r.string_array(FIRST).unwrap().to_vec();
    assert_eq!(slots.len(), 1);
    let mut wrong = translated;
    wrong[4] = 1;
    assert!(add(&mut r, &[0; 4], &wrong, ja).is_err());
    wrong[4] = 0;
    wrong[12] = 0;
    assert!(add(&mut r, &[0; 4], &wrong[..16], ja).is_err());
    add(&mut r, &[0; 4], &translated, ja).unwrap();
    for (language, expected) in [("en", "Dark"), ("ja-JP", "ダーク"), ("pt", "Dark")] {
        r.select_language(language);
        assert_eq!(r.text(slots[0]), Ok(expected));
    }
}

#[test]
#[ignore = "requires original ORBITA_TEXTVIEWER_APK"]
fn string_array_textviewer_reads_both_original_bags_without_granting_launch() {
    extern crate std;
    let apk = std::fs::read(std::env::var_os("ORBITA_TEXTVIEWER_APK").unwrap()).unwrap();
    let proof = crate::Signature::verify_at(apk.len(), |at, out| {
        out.copy_from_slice(apk.get(at..at.checked_add(out.len())?)?);
        Some(out.len())
    })
    .unwrap();
    let hex = |id: [u8; 32]| {
        id.iter()
            .map(|b| alloc::format!("{b:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        hex(proof.file_sha256),
        "8c6a43fbcbe01888d382d7be8266146f0d808d580a2744c04122f9130f93ad2c"
    );
    assert_eq!(
        hex(proof.certificate_sha256),
        "7eeb379c491a6ef8a3745fa7303e3256d1e11fc37a95294fe41581e1cef1a676"
    );

    // Use both unmodified chunks in situ. Later unsupported resources and
    // framework calls must still block this complete application.
    let zip = Archive::open(&apk).unwrap();
    let raw = zip
        .extract_cow("resources.arsc", 256 * 1024)
        .unwrap()
        .unwrap();
    let mut all = raw.as_ref();
    let root = take(&mut all, 2).unwrap();
    let mut tables = &root.bytes[root.header..];
    let values = strings(&mut tables).unwrap();
    let pkg = take(&mut tables, 0x200).unwrap();
    let mut rest = &pkg.bytes[pkg.header..];
    let types = strings(&mut rest).unwrap();
    let keys = strings(&mut rest).unwrap();
    assert_eq!(types[0], "array");
    let spec = take(&mut rest, 0x202).unwrap();
    assert_eq!(word(spec.bytes, 12), Ok(4));
    let mut res = Resources::default();
    for expected in [Locale::default(), Locale::parse("ja").unwrap()] {
        let chunk = take(&mut rest, 0x201).unwrap();
        let data = chunk.bytes;
        assert_eq!(word(data, 8), Ok(1));
        let locale = Locale::configuration(&data[24..chunk.header]).unwrap();
        assert!(locale == expected);
        let start = word(data, 16).unwrap() as usize;
        read(
            &data[chunk.header..start],
            &data[start..],
            1,
            locale,
            &keys,
            &values,
            &mut res,
        )
        .unwrap();
    }
    assert_eq!(res.arrays.len(), 4);
    for (language, expected) in [
        ("en", ["Dark", "Black", "Light"]),
        ("ja-JP", ["ダーク", "ブラック", "ライト"]),
    ] {
        res.select_language(language);
        let texts = |id| {
            res.string_array(id)
                .unwrap()
                .iter()
                .map(|&slot| res.text(slot).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(FIRST + 2), expected);
        assert_eq!(texts(FIRST + 1), ["12", "14", "18", "20", "22"]);
        assert_eq!(texts(FIRST + 3), ["dark", "black", "light"]);
    }
    // Read the full table and the original menu. All visible labels
    // come from this APK. The Fragment lifecycle is checked separately.
    let mut table = super::super::read(&raw, "com.github.nclok1405.textviewer", None).unwrap();
    assert_eq!(table.menus.len(), 1);
    assert_eq!(table.ids.len(), 14);
    // The unqualified bags are Holo, Holo with an opaque black background,
    // and Holo.Light.DarkActionBar. No SDK override is advertised.
    for (index, expected) in [WindowTheme::Dark, WindowTheme::Black, WindowTheme::Light]
        .into_iter()
        .enumerate()
    {
        assert_eq!(table.res.theme(0x7f0a_0000 + index as u32), Ok(expected));
    }
    assert_eq!(table.res.theme(0x7f0a_0003), Err(Bad));
    for (index, expected) in [16., 16., 72.].into_iter().enumerate() {
        let value = table.res.dimension(0x7f03_0000 + index as u32).unwrap();
        assert_eq!(value.pixels(1.5), expected * 1.5);
    }
    let used = crate::resources::menu::read(&zip, &mut table).unwrap();
    assert!((1..=256 * 1024).contains(&used));
    const MENU: u32 = 0x7f07_0000;
    const FIRST_ID: u32 = 0x7f05_0000;
    assert!(table.res.options_menu(FIRST_ID).is_err());
    for (language, labels) in [
        (
            "en",
            [
                "Open",
                "Settings",
                "Share",
                "View in Other App",
                "Edit in Other App",
                "Scroll to Top",
                "Scroll to Bottom",
                "Close",
            ],
        ),
        (
            "ja-JP",
            [
                "開く",
                "設定",
                "共有",
                "別アプリで表示",
                "別アプリで編集",
                "最上部にスクロール",
                "最下部にスクロール",
                "閉じる",
            ],
        ),
    ] {
        table.res.select_language(language);
        let mut menu = table.res.options_menu(MENU).unwrap();
        let mut items = menu.visible_items();
        for (i, (offset, title)) in [8, 11, 12, 13, 7, 10, 9, 6]
            .into_iter()
            .zip(labels)
            .enumerate()
        {
            let item = items.next().unwrap();
            assert_eq!(item.id(), FIRST_ID + offset);
            assert_eq!(item.title(), title);
            assert_eq!(item.icon_id(), (i < 2).then_some(0x7f04_0000 + i as u32));
            assert_eq!(item.show_if_room(), i < 2);
        }
        assert!(items.next().is_none());
        drop(items);
        assert!(menu.find_item(0x0102_0001).is_none());
        for offset in [12, 13, 7, 10, 9, 6] {
            let item = menu.find_item(FIRST_ID + offset).unwrap();
            assert_eq!(item.set_visible(false).id(), FIRST_ID + offset);
        }
        assert_eq!(
            menu.visible_items()
                .map(|item| item.title())
                .collect::<Vec<_>>(),
            labels[..2]
        );
        assert_eq!(
            table
                .res
                .options_menu(MENU)
                .unwrap()
                .visible_items()
                .count(),
            8
        );
        menu.find_item(FIRST_ID + 6).unwrap().set_visible(true);
        assert_eq!(menu.visible_items().last().unwrap().title(), labels[7]);
    }
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    assert!(matches!(package.options_menu(MENU), Err(Error::Framework)));
    let complete = Resources::read(&zip, "com.github.nclok1405.textviewer").unwrap();
    let host = complete.layout(0x7f06_0000).unwrap();
    assert_eq!(host.len(), 1);
    assert!(host[0].kind == Node::Frame && host[0].id == 0x7f05_0001 && host[0].parent.is_none());
    let panel = complete.layout(0x7f06_0001).unwrap();
    assert_eq!(panel.len(), 6);
    for (item, (kind, parent)) in panel.iter().zip([
        (Node::Frame, None),
        (Node::Column, Some(0)),
        (Node::Button, Some(1)),
        (Node::Scroll, Some(0)),
        (Node::Column, Some(3)),
        (Node::Text, Some(4)),
    ]) {
        assert!(item.kind == kind && item.parent == parent && item.frame.is_some());
    }
    assert!(panel[1].frame.unwrap().center && panel[2].frame.unwrap().wrap_width);
    assert_eq!(complete.text(panel[2].text.unwrap()), Ok("Open"));
    assert_eq!(panel[4].padding, [16, 72, 16, 16]);
    assert_eq!(package.installable(), Err(Error::Framework));
    crate::resources::preference::tests::textviewer(&zip, &package, complete);
}
