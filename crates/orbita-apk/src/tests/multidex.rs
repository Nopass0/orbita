//! The signed split APKs use exactly the same source as the single-DEX
//! examples. Repacked variants below are intentionally unsigned test data.
use super::*;

const JOT: &[u8] = include_bytes!("../../tests/jot/Jot-split.apk");
const JOT_IDS: &[u8] = include_bytes!("../../tests/jot/Jot-ids.apk");
const JOT_CONSTANTS: &[u8] = include_bytes!("../../tests/jot/Jot-constants.apk");
const BASKET: &[u8] = include_bytes!("../../tests/basket/Basket-split.apk");
const STEPS: &[u8] = include_bytes!("../../tests/inherited/StepsMulti.apk");

fn repack(bytes: &[u8], second: &str, reverse: bool) -> Vec<u8> {
    let apk = Archive::open(bytes).unwrap();
    let entries: Vec<_> = apk
        .names()
        .map(|name| {
            let data = apk.extract(name, 65536).unwrap().unwrap();
            let name = match name {
                "classes.dex" if reverse => second,
                "classes2.dex" if reverse => "classes.dex",
                "classes2.dex" => second,
                _ => name,
            };
            (name, data)
        })
        .collect();
    zip(&entries
        .iter()
        .map(|(n, d)| (*n, d.as_slice()))
        .collect::<Vec<_>>())
}

#[test]
fn explicit_intent_screen_and_preferences_can_live_in_a_second_dex() {
    for source in [JOT, JOT_IDS, JOT_CONSTANTS] {
        assert_eq!(
            Package::inspect(source.to_vec()).unwrap().installable(),
            Ok(())
        );
        for bytes in [source.to_vec(), repack(source, "classes2.dex", true)] {
            let shortcut = Shortcut::inspect(&bytes, "dev.orbita.jot", "en").unwrap();
            assert_eq!(shortcut.label, "Jot");
            let pkg = Package::inspect(bytes).unwrap();
            assert_eq!(pkg.info().dex_files, 2);
            assert_eq!(pkg.compatible(), Ok(()));
            assert!(pkg.uses_preferences());
            let mut app = fixture_activity(pkg);
            app.replace_text(1, "Луна").unwrap();
            app.click(2).unwrap();
            assert_eq!(app.depth(), 2);
            assert_eq!(app.title(), "Preview");
            assert_eq!(app.views()[0].text, "Луна");
            assert_eq!(app.views()[1].text, "Characters · 4");
            assert!(app.back().unwrap());
            assert!(!app.needs_save());
            app.click(2).unwrap();
            app.click(2).unwrap();
            assert_eq!(app.depth(), 1);
            assert!(app.needs_save());
            app.replace_text(1, "new").unwrap();
            app.click(3).unwrap();
            assert_eq!(app.views()[1].text, "Луна");
        }
    }
}

#[test]
fn static_helper_calls_resolve_by_owner_name_and_signature_in_either_order() {
    for bytes in [BASKET.to_vec(), repack(BASKET, "classes2.dex", true)] {
        let pkg = Package::inspect(bytes).unwrap();
        assert_eq!(pkg.compatible(), Ok(()));
        let mut app = fixture_activity(pkg);
        app.click(3).unwrap();
        app.click(10).unwrap();
        assert_eq!(app.views()[0].text, "В корзине 2\nСумма 14");
    }
}

#[test]
fn parent_and_child_share_one_activity_in_either_dex_order() {
    for (signed, bytes) in [
        (true, STEPS.to_vec()),
        (false, repack(STEPS, "classes2.dex", true)),
    ] {
        let pkg = Package::inspect(bytes).unwrap();
        assert_eq!(pkg.info().dex_files, 2);
        assert_eq!(pkg.compatible(), Ok(()));
        if signed {
            assert!(matches!(pkg.signature(), Signature::V2(_)));
            assert_eq!(pkg.installable(), Ok(()));
        } else {
            assert_eq!(pkg.installable(), Err(Error::SignerUnsupported));
        }
        let mut app = fixture_activity(pkg);
        assert_eq!(app.depth(), 1);
        // The parent sets the title. The child's views and listener must
        // survive both calls into a different DEX on this same receiver.
        assert_eq!(app.title(), "Reading log");
        assert_eq!(app.views()[0].text, "Pages read today");
        assert_eq!(app.views()[1].text, "0");
        for value in ["1", "2"] {
            app.click(2).unwrap();
            assert_eq!(app.views()[1].text, value);
            assert_eq!(app.title(), "Reading log");
        }
    }
}

#[test]
fn signed_steps_app_resolves_an_abstract_parent_and_the_application_context() {
    let bytes = include_bytes!("../../tests/stepsapp/StepsApp.apk");
    let pkg = Package::inspect(bytes.to_vec()).unwrap();
    assert!(matches!(pkg.signature(), Signature::V2(_)));
    assert_eq!(pkg.installable(), Ok(()));
    assert_eq!(pkg.info().dex_files, 2);
    assert!(!pkg.info().custom_application);
    assert_eq!(pkg.info().id, "dev.orbita.stepsapp");
    assert_eq!(
        pkg.info().launcher.as_deref(),
        Some("dev.orbita.stepsapp.PageActivity")
    );
    let mut app = pkg.launch().unwrap();
    for pages in ["0", "1", "2"] {
        if pages != "0" {
            app.click(2).unwrap();
        }
        // Only the public abstract parent can supply this name. A null
        // Application or an Activity alias makes its onCreate set "Error".
        assert_eq!(app.title(), "dev.orbita.stepsapp");
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[0].text, "Pages read today");
        assert_eq!(app.views()[1].text, pages);
        assert_eq!(app.views()[2].text, "Finished a page");
    }
}

#[test]
fn inherited_on_create_dispatches_the_nearest_body_and_keeps_the_leaf_handler() {
    let original = include_bytes!("../../tests/stepsbase/StepsBase.apk");
    for (signed, bytes) in [
        (true, original.to_vec()),
        (false, repack(original, "classes2.dex", true)),
    ] {
        let pkg = Package::inspect(bytes).unwrap();
        assert_eq!(pkg.info().dex_files, 2);
        assert_eq!(pkg.info().id, "dev.orbita.stepsbase");
        assert_eq!(pkg.compatible(), Ok(()));
        if signed {
            assert!(matches!(pkg.signature(), Signature::V2(_)));
            assert_eq!(pkg.installable(), Ok(()));
        } else {
            assert_eq!(pkg.installable(), Err(Error::SignerUnsupported));
        }
        let mut app = fixture_activity(pkg);
        // TitleActivity supplies the title, BookActivity inflates the
        // XML layout, and only PageActivity defines finished(View).
        assert_eq!(app.title(), "Reading log");
        assert_eq!(app.views()[0].text, "Pages read today");
        assert_eq!(app.views()[1].text, "0");
        for value in ["1", "2"] {
            app.click(2).unwrap();
            assert_eq!(app.views()[1].text, value);
            assert_eq!(app.title(), "Reading log");
            assert_eq!(app.depth(), 1);
        }
    }
}

#[test]
fn steps_app_reads_both_inherited_fields_in_either_dex_order() {
    let archive = Archive::open(include_bytes!("../../tests/stepsapp/StepsApp.apk")).unwrap();
    let mut files =
        ["classes.dex", "classes2.dex"].map(|name| archive.extract(name, 65_536).unwrap().unwrap());
    for _ in 0..2 {
        let program = dex::Program::parse_package(
            &files,
            "dev.orbita.stepsapp.PageActivity",
            &[],
            &[],
            "dev.orbita.stepsapp",
            None,
        )
        .unwrap();
        let mut app = Activity::new(program, Preferences::default()).unwrap();
        // The parent creates progress and assigns pagesPerTap = 1.
        // A second slot for either reference breaks the first tap.
        assert_eq!(app.views()[1].text, "0");
        app.click(2).unwrap();
        assert_eq!(app.views()[1].text, "1");
        app.click(2).unwrap();
        assert_eq!(app.views()[1].text, "2");
        assert_eq!(app.title(), "dev.orbita.stepsapp");
        files.reverse();
    }
}

#[test]
fn missing_aliased_and_excess_dex_numbers_block_review_and_shortcuts() {
    for name in [
        "classes0.dex",
        "classes1.dex",
        "classes02.dex",
        "classes3.dex",
        "classes5.dex",
    ] {
        let bytes = repack(JOT, name, false);
        assert!(Shortcut::inspect(&bytes, "dev.orbita.jot", "en").is_err());
        let pkg = Package::inspect(bytes).unwrap();
        assert_eq!(pkg.compatible(), Err(Error::Multidex));
        assert!(matches!(pkg.launch(), Err(Error::Multidex)));
    }
    let (manifest, dex) = parts();
    let files = [
        ("AndroidManifest.xml", manifest.as_slice()),
        ("classes.dex", dex.as_slice()),
        ("classes2.dex", &dex),
        ("classes3.dex", &dex),
        ("classes4.dex", &dex),
        ("classes5.dex", &dex),
    ];
    let pkg = Package::inspect(zip(&files)).unwrap();
    assert_eq!(pkg.compatible(), Err(Error::Multidex));
}

#[test]
fn every_unit_is_verified_before_launch_and_uses_the_same_budget() {
    let apk = Archive::open(BASKET).unwrap();
    let part = |name| apk.extract(name, 65536).unwrap().unwrap();
    let primary = part("classes.dex");
    let mut helper = part("classes2.dex");
    let name = "dev.orbita.basket.BasketActivity";
    let parse = |files: &[Vec<u8>]| dex::Program::parse(files, name, &[]).err();
    assert_eq!(
        parse(core::slice::from_ref(&primary)),
        Some(Error::Framework)
    );
    assert_eq!(parse(core::slice::from_ref(&helper)), Some(Error::Launcher));
    helper[128] ^= 1;
    assert_eq!(parse(&[primary.clone(), helper]), Some(Error::Integrity));
    let extra = alloc::vec![0; DEX_LIMIT - primary.len() + 1];
    assert_eq!(parse(&[primary, extra]), Some(Error::Limit));
}
