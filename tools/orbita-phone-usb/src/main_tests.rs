use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(unix)]
use transport::{Request, Tool, Transport};

fn temporary(label: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("orbita usb {label} {}-{now}", std::process::id()))
}
use std::path::PathBuf;

#[test]
fn reports_are_create_only() {
    let report = temporary("report.json");
    save(&report, b"preserve").unwrap();
    assert!(save(&report, b"replace").is_err());
    assert_eq!(fs::read(&report).unwrap(), b"preserve");
    fs::remove_file(report).unwrap();
}

#[test]
fn explicit_missing_tools_do_not_fall_back_to_other_binaries() {
    assert!(Sdk::locate(Some(temporary("missing"))).is_err());
}

#[cfg(unix)]
#[test]
fn sdk_uses_argument_vectors_and_untrusted_output_stays_out_of_reports() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temporary("platform-tools");
    fs::create_dir(&dir).unwrap();
    let adb = dir.join("adb");
    let fastboot = dir.join("fastboot");
    fs::write(
        &adb,
        r#"#!/bin/sh
case "$*" in
"devices -l") printf 'List of devices attached\nUSB_DEMO_400 device usb:2-1\n';;
"-s USB_DEMO_400 shell getprop ro.product.model") printf 'Phone <Demo>\r\n';;
"-s USB_DEMO_400 shell getprop "*) printf '\n';;
*) exit 1;;
esac
"#,
    )
    .unwrap();
    fs::write(
        &fastboot,
        r#"#!/bin/sh
case "$*" in
"devices -l") printf 'USB_LOADER_005 fastboot usb:2-2\n';;
"-s USB_LOADER_005 getvar product") printf 'product: demo-phone\n' >&2;;
*) printf 'unknown variable\n' >&2; exit 1;;
esac
"#,
    )
    .unwrap();
    for p in [&adb, &fastboot] {
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let sdk = Sdk::locate(Some(dir.clone())).unwrap();
    let report = report::collect(&sdk, false, None);
    let html = report.html();
    assert!(html.contains("Phone &lt;Demo&gt;"));
    assert!(html.contains("demo-phone"));
    for s in ["USB_DEMO_400", "USB_LOADER_005", "unknown variable"] {
        assert!(!html.contains(s));
    }
    assert!(!report.compatible());
    fs::remove_file(&fastboot).unwrap();
    assert!(sdk.query(Request::Devices(Tool::Fastboot)).is_err());
    fs::remove_file(adb).unwrap();
    fs::remove_dir(dir).unwrap();
}
