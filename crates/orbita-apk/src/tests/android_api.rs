//! The host's symbol report must stay separate from package admission.
use super::*;

#[test]
fn android_api_reports_each_exact_signature_once_across_dex_files() {
    let single = AndroidApi::inspect(include_bytes!("../../tests/jot/Jot.apk")).unwrap();
    let split = AndroidApi::inspect(include_bytes!("../../tests/jot/Jot-split.apk")).unwrap();
    assert_eq!((single.files, split.files), (1, 2));
    assert_eq!(single.methods, split.methods);
    assert_eq!(split.methods.len(), split.matched);
    let details = AndroidApi::inspect(include_bytes!("../../tests/details/Details.apk")).unwrap();
    assert_eq!(
        details
            .methods
            .get("Landroid/net/Uri;->getHost()Ljava/lang/String;"),
        Some(&true)
    );
    assert!(
        !details
            .methods
            .contains_key("Landroid/net/Uri;->getHost()I")
    );
    assert!(
        details
            .methods
            .keys()
            .all(|name| name.starts_with("Landroid/"))
    );
}

#[test]
fn android_api_rejects_missing_names_dex_corruption_and_truncation() {
    let (manifest, mut dex) = parts();
    let xml = ("AndroidManifest.xml", manifest.as_slice());
    let classes = ("classes.dex", dex.as_slice());
    let inspect = |files: &[(&str, &[u8])]| AndroidApi::inspect(&zip(files)).unwrap_err();
    assert_eq!(inspect(&[classes]), Error::Manifest);
    assert_eq!(inspect(&[xml]), Error::Multidex);
    for invalid in [
        "classes0.dex",
        "classes1.dex",
        "classes02.dex",
        "classes3.dex",
        "classes33.dex",
    ] {
        assert_eq!(inspect(&[xml, classes, (invalid, &dex)]), Error::Multidex);
    }
    assert_eq!(inspect(&[xml, ("classes.dex", &dex[..96])]), Error::Dex);
    *dex.last_mut().unwrap() ^= 1;
    // ZIP CRC agrees with the new payload. The DEX checksum must still fail.
    assert_eq!(inspect(&[xml, ("classes.dex", &dex)]), Error::Integrity);
}

#[test]
fn java_dex_symbols_are_a_separate_exact_scope() {
    let bytes = include_bytes!("../../tests/envelope/Envelope.apk");
    let java = AndroidApi::inspect_java(bytes).unwrap();
    let android = AndroidApi::inspect(bytes).unwrap();
    assert_eq!(java.files, android.files);
    assert_eq!(
        java.methods.get("Ljava/lang/String;->length()I"),
        Some(&true)
    );
    assert!(
        java.methods
            .keys()
            .all(|symbol| symbol.starts_with("Ljava/") && !android.methods.contains_key(symbol))
    );
}

#[test]
fn entry_method_report_checks_all_dex_files_without_launching_the_apk() {
    let app = include_bytes!("../../tests/application/Application.apk");
    let report = AndroidApi::lifecycle(app).unwrap().join("\n");
    assert!(report.starts_with("AppComponentFactory Ldev/orbita/application/JournalFactory;"));
    for method in [
        "<init>",
        "instantiateApplication",
        "instantiateProvider",
        "instantiateActivity",
    ] {
        assert!(report.contains(&format!(
            "known signature Landroid/app/AppComponentFactory;->{method}("
        )));
    }
    assert!(report.contains("Application Ldev/orbita/application/JournalApplication;"));
    assert!(report.contains("known signature Landroid/app/Application;-><init>()V"));
    assert!(report.contains("known signature Landroid/app/Application;->onCreate()V"));
    assert!(report.contains("Provider Ldev/orbita/application/JournalProvider;"));
    assert!(report.contains("known signature Landroid/content/ContentProvider;-><init>()V"));
    assert!(report.contains("onCreate()Z"));
    assert!(report.contains("Activity Ldev/orbita/application/StartActivity;"));
    assert!(!report.contains("Application launches"));
    assert!(!report.contains("NextActivity"));
    let split = include_bytes!("../../tests/jot/Jot-split.apk");
    let report = AndroidApi::lifecycle(split).unwrap();
    assert!(report[0].starts_with("Activity Ldev/orbita/jot/JotActivity;"));
    assert!(AndroidApi::lifecycle(&split[..split.len() - 1]).is_err());
    let (manifest, mut dex) = parts();
    *dex.last_mut().unwrap() ^= 1;
    let modified = zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)]);
    assert_eq!(AndroidApi::lifecycle(&modified), Err(Error::Integrity));
}

#[test]
fn entry_method_report_identifies_send_and_shared_launchers_once() {
    for (apk, class, actions) in [
        (
            include_bytes!("../../tests/echo/Echo.apk").as_slice(),
            "dev/orbita/echo/EchoActivity",
            "  entry SEND text/plain",
        ),
        (
            include_bytes!("../../tests/relay/Relay.apk").as_slice(),
            "dev/orbita/relay/NoteActivity",
            "  entry MAIN + SEND text/plain",
        ),
    ] {
        let report = AndroidApi::lifecycle(apk).unwrap();
        assert!(report[0].starts_with(&format!("Activity L{class}; extends ")));
        assert_eq!(report[1], actions);
        assert_eq!(
            report.iter().filter(|s| s.starts_with("Activity ")).count(),
            1
        );
        assert!(report.iter().any(|s| s.starts_with("  <init>()V code@")));
        assert!(
            report
                .iter()
                .any(|s| s.starts_with("  onCreate(Landroid/os/Bundle;)V code@"))
        );
    }
}

#[test]
fn send_only_entry_can_live_in_a_second_dex_but_cannot_be_duplicated() {
    let apk = Archive::open(include_bytes!("../../tests/echo/Echo.apk")).unwrap();
    let part = |name| apk.extract(name, 65536).unwrap().unwrap();
    let manifest = part("AndroidManifest.xml");
    let receiver = part("classes.dex");
    let report = |first: &[u8]| {
        AndroidApi::lifecycle(&zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", first),
            ("classes2.dex", &receiver),
        ]))
    };
    let (_, mut other) = parts();
    let rows = report(&other).unwrap();
    assert!(rows[0].contains("Ldev/orbita/echo/EchoActivity;"));
    assert!(rows[0].ends_with("(DEX 2)"));
    assert_eq!(report(&receiver), Err(Error::Multidex));
    *other.last_mut().unwrap() ^= 1;
    assert_eq!(report(&other), Err(Error::Integrity));
}

#[test]
fn lifecycle_and_preview_can_share_large_directory_rules_without_admission() {
    let (manifest, dex) = parts();
    let names: Vec<_> = (0..2047).map(|i| format!("assets/item{i}")).collect();
    let mut files = alloc::vec![
        ("AndroidManifest.xml", manifest.as_slice()),
        ("classes.dex", dex.as_slice()),
    ];
    files.extend(names.iter().map(|name| (name.as_str(), &[][..])));
    let mut bytes = zip(&files);
    assert!(bytes.len() < MAX_APK);
    assert!(matches!(Package::inspect(bytes.clone()), Err(Error::Limit)));
    let info = Info::preview(&bytes).unwrap();
    assert_eq!(info.id, "dev.orbita.counter");
    assert_eq!(info.dex_files, 1);
    assert!(AndroidApi::lifecycle(&bytes).unwrap()[0].contains("CounterActivity"));
    bytes[30 + "AndroidManifest.xml".len()] ^= 1;
    assert_eq!(Info::preview(&bytes), Err(Error::Integrity));
    assert_eq!(AndroidApi::lifecycle(&bytes), Err(Error::Integrity));
}
