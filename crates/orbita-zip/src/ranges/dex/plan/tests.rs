use super::*;
use crate::Writer;

fn apk(secondary: &str) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.file(secondary, b"two").unwrap();
    writer.file("classes.dex", b"one").unwrap();
    writer.file("AndroidManifest.xml", b"manifest").unwrap();
    writer.file("resources.arsc", b"table").unwrap();
    writer.file("res/xml/files.xml", b"paths").unwrap();
    writer.finish().unwrap()
}

fn input(bytes: &[u8]) -> impl Fn(usize, &mut [u8]) -> Option<usize> + Copy + '_ {
    |at, out| {
        out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
        Some(out.len())
    }
}

fn plan(bytes: &[u8]) -> (crate::Layout, AndroidModulePlan) {
    let (report, layout, plan) =
        AndroidModulePlan::report(bytes.len(), input(bytes), |m, names| {
            (m.to_vec(), names.count())
        })
        .unwrap()
        .unwrap();
    assert_eq!(report, (b"manifest".to_vec(), 5));
    (layout, plan.unwrap())
}

#[test]
fn resumed_zip_reads_only_manifest_and_selected_dex_and_keeps_provider_locations() {
    let bytes = apk("classes2.dex");
    let source = input(&bytes);
    let (layout, plan) = plan(&bytes);
    let mut delivered = 0;
    let (manifest, mut members, current) = plan
        .resume(bytes.len(), layout, |at, out| {
            delivered += out.len();
            source(at, out)
        })
        .unwrap();
    assert_eq!(layout, current);
    assert_eq!(manifest, b"manifest");
    let providers = members.take_provider_files().unwrap();
    assert!(members.take_provider_files().is_none());
    let mut count = 0;
    members
        .scan::<Error>(|file, body, _| {
            count += 1;
            assert_eq!(file, count);
            assert_eq!(body, if file == 1 { b"one" } else { b"two" });
            Ok(())
        })
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(delivered, b"manifestonetwo".len());
    assert_eq!(providers.table(source).unwrap(), b"table");
    assert_eq!(
        providers.xml("res/xml/files.xml", source).unwrap(),
        b"paths"
    );
}

#[test]
fn borrowed_index_has_identical_headers_and_an_independent_module_scan() {
    let bytes = apk("classes2.dex");
    let (ordinary, expected) = crate::Index::open_with_layout(&bytes).unwrap();
    let (index, layout, plan) = AndroidModulePlan::index(&bytes).unwrap();
    assert_eq!(layout, expected);
    assert!(index.names().eq(ordinary.names()));
    for name in index.names() {
        let before = ordinary.header(name).unwrap();
        let after = index.header(name).unwrap();
        assert_eq!(before.declared, after.declared);
        assert_eq!(before.prefix, after.prefix);
    }
    let (manifest, mut files, _) = plan
        .unwrap()
        .resume(bytes.len(), layout, input(&bytes))
        .unwrap();
    assert_eq!(manifest, b"manifest");
    assert_eq!(
        files
            .take_provider_files()
            .unwrap()
            .table(input(&bytes))
            .unwrap(),
        b"table"
    );
    let reader = files.scan::<Error>(|_, _, _| Ok(())).unwrap();
    assert_eq!(reader.files(), 2);
    assert_eq!(index.metadata("classes.dex").unwrap().unwrap(), b"one");
}

#[test]
fn unsupported_dex_names_or_holes_keep_the_read_only_report_but_never_a_plan() {
    for name in [
        "classes01.dex",
        "classes1.dex",
        "classes3.dex",
        "classes33.dex",
    ] {
        let bytes = apk(name);
        let (report, _, plan) =
            AndroidModulePlan::report(bytes.len(), input(&bytes), |m, _| m.to_vec())
                .unwrap()
                .unwrap();
        assert_eq!(report, b"manifest");
        assert!(plan.is_none());
        let (index, _, borrowed) = AndroidModulePlan::index(&bytes).unwrap();
        assert!(borrowed.is_none());
        assert_eq!(
            index.metadata("AndroidManifest.xml").unwrap().unwrap(),
            b"manifest"
        );
        assert!(AndroidModules::open(bytes.len(), input(&bytes)).is_err());
    }
}

#[test]
fn a_stale_layout_or_size_is_rejected_before_reading_and_crc_is_still_required() {
    let bytes = apk("classes2.dex");
    let n = bytes.len();
    let (layout, wrong_size) = plan(&bytes);
    assert!(wrong_size.resume(n + 1, layout, |_, _| panic!()).is_err());
    let (mut changed, stale) = plan(&bytes);
    changed.central -= 1;
    assert!(stale.resume(n, changed, |_, _| panic!()).is_err());
    let (_, short) = plan(&bytes);
    assert!(short.resume(n, layout, |_, _| Some(0)).is_err());
    let (_, manifest) = plan(&bytes);
    assert!(
        manifest
            .resume(n, layout, |_, out| Some(out.len()))
            .is_err()
    );
    let (_, dex) = plan(&bytes);
    let (_, members, _) = dex
        .resume(n, layout, |at, out| {
            input(&bytes)(at, out)?;
            if out == b"two" {
                out[0] ^= 1;
            }
            Some(out.len())
        })
        .unwrap();
    assert_eq!(
        members.scan::<Error>(|_, _, _| Ok(())).err(),
        Some(Error::Integrity)
    );
}

#[test]
fn broken_local_header_cannot_issue_a_plan() {
    let mut bytes = apk("classes2.dex");
    bytes[0] ^= 1;
    assert!(AndroidModulePlan::index(&bytes).is_err());
    assert!(AndroidModulePlan::report(bytes.len(), input(&bytes), |_, _| panic!()).is_err());
}
