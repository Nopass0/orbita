//! Directory lookups never issue launch authority or validate instructions.
use super::*;

const STEPS: &[u8] = include_bytes!("../../tests/stepsbase/StepsBase.apk");
const PAGE: &str = "Ldev/orbita/stepsbase/PageActivity;";
const BOOK: &str = "Ldev/orbita/stepsbase/BookActivity;";
const SECTION: &str = "Ldev/orbita/reading/SectionActivity;";
const TITLE: &str = "Ldev/orbita/reading/TitleActivity;";
const OWNER: &str = "Ldev/orbita/counter/CounterActivity;";
const BUNDLE: &str = "(Landroid/os/Bundle;)V";

fn word(bytes: &[u8], p: usize) -> usize {
    u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()) as usize
}

fn change(dex: &mut [u8], alter: impl FnOnce(&mut [u8], usize)) {
    use sha1::{Digest, Sha1};
    let first = word(dex, 100);
    alter(dex, first);
    let digest = Sha1::digest(&dex[32..]);
    dex[12..32].copy_from_slice(&digest);
    let checksum = adler2::adler32_slice(&dex[12..]);
    dex[8..12].copy_from_slice(&checksum.to_le_bytes());
}

fn altered_counter(alter: impl FnOnce(&mut [u8], usize)) -> Vec<u8> {
    let (manifest, mut dex) = parts();
    change(&mut dex, alter);
    zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)])
}

#[test]
fn signed_snapshot_and_static_view_agree_across_independent_dex_ids() {
    let package = Package::inspect(STEPS.to_vec()).unwrap();
    for index in [
        package.class_index().unwrap(),
        DexIndex::inspect(STEPS).unwrap(),
    ] {
        assert_eq!(index.classes(), 7);
        assert_eq!(index.dex_bytes(), 3060);
        assert!(index.directory_bytes() < 256);
        assert_eq!(
            index.lineage(PAGE).unwrap(),
            [PAGE, BOOK, SECTION, TITLE, "Landroid/app/Activity;"]
        );
        let class = |owner| index.class(owner).unwrap().unwrap();
        assert!(class(PAGE).method("onCreate", BUNDLE).is_none());
        assert!(
            class(PAGE)
                .method("finished", "(Landroid/view/View;)V")
                .is_some()
        );
        assert_eq!(class(SECTION).parent.as_deref(), Some(TITLE));
        for (owner, file) in [(BOOK, 1), (TITLE, 2)] {
            let found = class(owner);
            assert_eq!(found.file, file);
            assert!(found.method("onCreate", "()V").is_none());
            assert!(found.method("onCreate", "(Landroid/os/Bundle;)I").is_none());
            let method = found.method("onCreate", BUNDLE).unwrap();
            assert!(!method.direct);
            assert!(method.code_units > 0 && method.code_offset.is_some());
            assert!(found.method("<init>", "()V").unwrap().direct);
        }
        assert!(index.class("Landroid/app/Activity;").unwrap().is_none());
        assert!(index.lineage("Lmissing;").unwrap().is_empty());
        assert!(matches!(index.class("Lbad//name;"), Err(Error::Dex)));
    }
}

#[test]
fn unsigned_inspection_never_grants_the_package_lookup() {
    let bytes = altered_counter(|_, _| {});
    assert!(
        DexIndex::inspect(&bytes)
            .unwrap()
            .class(OWNER)
            .unwrap()
            .is_some()
    );
    let package = Package::inspect(bytes).unwrap();
    assert_eq!(package.installable(), Err(Error::SignerUnsupported));
    assert!(matches!(
        package.class_index(),
        Err(Error::SignerUnsupported)
    ));
}

#[test]
fn every_member_is_checked_before_any_lookup() {
    let (manifest, mut dex) = parts();
    let pair = |name, other: &[u8]| {
        let apk = zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", &dex),
            (name, other),
        ]);
        DexIndex::inspect(&apk).map(|index| index.classes())
    };
    assert_eq!(pair("classes3.dex", &dex), Err(Error::Multidex));
    assert_eq!(pair("classes2.dex", &dex), Err(Error::Multidex));
    let mut bad = dex.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(pair("classes2.dex", &bad), Err(Error::Integrity));
    let steps = Archive::open(STEPS).unwrap();
    dex = steps.extract("classes.dex", 65536).unwrap().unwrap();
    change(&mut dex, |bytes, first| {
        bytes.copy_within(first..first + 4, first + 32)
    });
    let apk = zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)]);
    assert!(matches!(DexIndex::inspect(&apk), Err(Error::Dex)));
}

#[test]
fn checked_headers_cannot_hide_invalid_class_references_or_parent_cycles() {
    let outside = altered_counter(|bytes, def| bytes[def..def + 4].fill(255));
    assert!(matches!(DexIndex::inspect(&outside), Err(Error::Dex)));
    let overlapping = altered_counter(|bytes, _| bytes.copy_within(60..64, 68));
    assert!(matches!(DexIndex::inspect(&overlapping), Err(Error::Dex)));
    for bytes in [
        altered_counter(|bytes, def| bytes.copy_within(def..def + 4, def + 8)),
        altered_counter(|bytes, def| bytes[def + 8..def + 12].fill(255)),
        altered_counter(|bytes, def| bytes[def + 24..def + 28].fill(255)),
    ] {
        let index = DexIndex::inspect(&bytes).unwrap();
        assert!(matches!(index.class(OWNER), Err(Error::Dex)));
    }
}

#[test]
fn checked_signatures_and_ranges_apply_to_the_requested_owner_only() {
    let source = DexIndex::inspect(COUNTER)
        .unwrap()
        .class(OWNER)
        .unwrap()
        .unwrap();
    let code = source
        .method("onCreate", BUNDLE)
        .unwrap()
        .code_offset
        .unwrap();
    let bad_code = altered_counter(|bytes, _| bytes[code + 12..code + 16].fill(255));
    let bad_proto = altered_counter(|bytes, _| {
        let proto = word(bytes, 76);
        let count = word(bytes, 72);
        for row in (proto..proto + 12 * count).step_by(12) {
            bytes[row..row + 4].fill(255);
        }
    });
    let wrong_owner = altered_counter(|bytes, def| {
        let methods = word(bytes, 92);
        let count = word(bytes, 88);
        let owner = word(bytes, def);
        for row in (methods..methods + count * 8).step_by(8) {
            if u16::from_le_bytes(bytes[row..row + 2].try_into().unwrap()) as usize == owner {
                bytes.copy_within(def + 8..def + 10, row);
            }
        }
    });
    for bytes in [bad_code, bad_proto, wrong_owner] {
        let index = DexIndex::inspect(&bytes).unwrap();
        assert!(index.class("Lmissing;").unwrap().is_none());
        assert!(matches!(index.class(OWNER), Err(Error::Dex)));
    }
}
