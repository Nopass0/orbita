use super::*;

fn rows(info: &Info) -> String {
    info.diagnostics
        .iter()
        .map(|v| v.text(false))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn read_only_dex_previews_agree_for_stored_deflated_and_split_files() {
    let (manifest, dex) = parts();
    let stored = zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)]);
    let expected = Info::metadata(COUNTER).unwrap();
    assert!(rows(&expected).contains("DEX 03"));
    assert!(rows(&expected).contains("classes 1"));
    assert_eq!(Info::inspect(COUNTER).unwrap(), expected);
    assert_eq!(Info::metadata(&stored).unwrap(), expected);
    assert_eq!(&expected, Package::inspect(stored).unwrap().info());
    let split = include_bytes!("../../tests/jot/Jot-split.apk");
    let report = rows(&Info::metadata(split).unwrap());
    assert_eq!(report.matches("DEX 03").count(), 2);
    assert!(report.contains("classes2.dex"));
    assert!(!report.contains("max"));
}

#[test]
fn cold_review_reuses_both_deflated_dex_members_and_borrows_stored_resources() {
    let apk = include_bytes!("../../tests/jot/Jot-split.apk");
    let archive = Archive::open(apk).unwrap();
    let (info, _) = Info::read(&archive).unwrap();
    let mut files = Vec::new();
    info.read_program(&archive, &mut files).unwrap();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|file| matches!(file, Cow::Owned(_))));
    let table = archive
        .extract_cow("resources.arsc", 256 * 1024)
        .unwrap()
        .unwrap();
    assert!(matches!(table, Cow::Borrowed(_)));
    let rows = crate::headers::inspect_with_dex(&info, archive.names(), &files, |name| {
        panic!("second header read for {name}")
    });
    assert_eq!(rows, Info::metadata(apk).unwrap().diagnostics);
    let package = Package::inspect(apk.to_vec()).unwrap();
    assert_eq!(package.info().diagnostics, rows);
    assert_eq!(package.installable(), Ok(()));
}

#[test]
fn failed_second_crc_only_previews_that_member_and_keeps_launch_blocked() {
    let (manifest, dex) = parts();
    let mut apk = zip(&[
        ("AndroidManifest.xml", &manifest),
        ("classes.dex", &dex),
        ("classes2.dex", &dex),
    ]);
    // Break the second member outside the prefix, keeping both ZIP CRCs
    // unchanged. A valid-looking DEX header must never rescue the program.
    let second = apk.windows(dex.len()).rposition(|v| v == dex).unwrap();
    apk[second + dex.len() - 1] ^= 1;
    let archive = Archive::open(&apk).unwrap();
    let (info, _) = Info::read(&archive).unwrap();
    let mut files = Vec::new();
    assert!(matches!(
        info.read_program(&archive, &mut files),
        Err(Error::Integrity)
    ));
    assert!(matches!(files.as_slice(), [Cow::Borrowed(_)]));
    let reads = core::cell::Cell::new(0);
    let rows = crate::headers::inspect_with_dex(&info, archive.names(), &files, |name| {
        assert_eq!(name, "classes2.dex");
        reads.set(reads.get() + 1);
        archive.header(name)
    });
    assert_eq!(reads.get(), 1);
    assert_eq!(rows, Info::metadata(&apk).unwrap().diagnostics);
    let package = Package::inspect(apk).unwrap();
    assert_eq!(package.info().diagnostics, rows);
    assert!(matches!(package.launch(), Err(Error::Integrity)));
}

fn so64(machine: u16) -> [u8; 64] {
    let mut h = [0; 64];
    h[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    h[16] = 3;
    h[18..20].copy_from_slice(&machine.to_le_bytes());
    h[20] = 1;
    h[52] = 64;
    h
}

#[test]
fn static_elf_and_abi_mismatches_never_enable_jni() {
    let (manifest, dex) = parts();
    let elf = so64(183);
    let x = so64(62);
    let odd = so64(525);
    let archive = zip(&[
        ("AndroidManifest.xml", &manifest),
        ("classes.dex", &dex),
        ("lib/x86_64/native.so", &x),
        ("lib/arm64-v8a/native.so", &elf),
        ("lib/arm64-v8a/wrong.so", &x),
        ("lib/wild/custom.so", &odd),
        ("lib/x86/broken.so", &x[..31]),
    ]);
    let info = Info::metadata(&archive).unwrap();
    let preview = rows(&info);
    for text in [
        "JNI and .so loading unavailable",
        "ELF64 · AArch64",
        "ELF64 · x86-64",
        "ABI mismatch",
        "EM 525 · unknown ABI",
        "Header unavailable",
    ] {
        assert!(preview.contains(text), "{preview}");
    }
    let pkg = Package::inspect(archive).unwrap();
    assert_eq!(pkg.info().diagnostics, info.diagnostics);
    assert_eq!(pkg.compatible(), Err(Error::Native));
    assert!(matches!(pkg.launch(), Err(Error::Native)));
}

#[test]
fn unverified_header_is_never_used_for_integrity_or_budget_authorization() {
    let (manifest, mut dex) = parts();
    let pack = |dex: &[u8]| zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", dex)]);
    dex[8] ^= 1;
    let apk = Package::inspect(pack(&dex)).unwrap();
    assert!(rows(apk.info()).contains("classes 1"));
    assert_eq!(apk.compatible(), Err(Error::Integrity));
    dex[4..7].copy_from_slice(b"042");
    let apk = Package::inspect(pack(&dex)).unwrap();
    assert!(rows(apk.info()).contains("042 · unsupported"));
    assert_eq!(apk.compatible(), Err(Error::Version));
    dex[4..7].copy_from_slice(b"035");
    dex[88..92].copy_from_slice(&u32::MAX.to_le_bytes());
    let apk = Package::inspect(pack(&dex)).unwrap();
    assert!(rows(apk.info()).contains("Header unavailable"));
    assert!(apk.compatible().is_err());
}

#[test]
fn diagnostics_budget_bounds_reads_file_names_and_output() {
    use core::cell::Cell;
    let count = Cell::new(0);
    let names = (0..26)
        .map(|i| format!("lib/arm64-v8a/hidden\u{202e}{i}.so"))
        .collect::<Vec<_>>();
    let info = Info::default();
    let summary = crate::headers::inspect(&info, names.iter().map(String::as_str), |_| {
        count.set(count.get() + 1);
        Some(orbita_zip::Header {
            declared: 64,
            prefix: Some(so64(183).to_vec()),
        })
    });
    assert_eq!(count.get(), 16);
    assert_eq!(summary.len(), 33);
    assert_eq!(summary.last().unwrap().text(false), "Headers omitted 10");
    assert!(summary.iter().all(|x| !x.text(false).contains('\u{202e}')));
}

#[test]
fn totals_charge_the_same_cross_dex_limits_as_the_runtime() {
    let mut header = [0u8; 112];
    header[..8].copy_from_slice(b"dex\n039\0");
    let size = 3 * 1024 * 1024;
    for (at, value) in [
        (32, size),
        (36, 112),
        (40, 0x12345678),
        (96, 19),
        (100, 112),
        (104, size - 1024),
        (108, 1024),
    ] {
        header[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    let mut info = Info {
        dex_files: 2,
        ..Info::default()
    };
    info.diagnostics =
        crate::headers::inspect(&info, ["classes.dex", "classes2.dex"].into_iter(), |_| {
            Some(orbita_zip::Header {
                declared: size,
                prefix: Some(header.to_vec()),
            })
        });
    let text = rows(&info);
    assert!(text.contains("Classes · 38 / 32 max"), "{text}");
    assert!(text.contains("DEX · 6291456 / 4194304 bytes max"));
}
