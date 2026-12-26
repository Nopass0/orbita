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
