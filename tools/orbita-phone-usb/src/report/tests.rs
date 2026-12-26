use super::*;
use crate::{
    Result,
    discover::mock::{ADB_ID, FAST_ID, Mock},
    profile::tests::demo,
    transport::{Request, Response},
};

#[test]
fn multiple_devices_omit_serial_paths_and_never_claim_compatibility() {
    let report = collect(&Mock::Multiple, true, None);
    assert_eq!(report.devices.len(), 3);
    assert!(!report.compatible());
    let html = report.html();
    let json = serde_json::to_string(&report).unwrap();
    for value in [
        ADB_ID,
        FAST_ID,
        "LABWAIT003",
        "usb:1",
        "transport_id",
        "{{THEME}}",
        "{{REPORT}}",
    ] {
        assert!(!html.contains(value) && !json.contains(value));
    }
    assert!(html.contains("Демонстрация"));
    assert!(html.contains("Android ARM64"));
    assert!(html.contains("Qualcomm"));
    assert!(html.contains("Ожидается согласие"));
    assert!(html.contains("Content-Security-Policy"));
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["simulation"], true);
    assert_eq!(json["devices"].as_array().unwrap().len(), 3);
}

struct BadTitle;
impl Transport for BadTitle {
    fn query(&self, r: Request<'_>) -> Result<Response> {
        if matches!(r, Request::Property(_, "ro.product.model")) {
            return Ok(Response {
                ok: true,
                stdout: "<script>&\"'".into(),
                stderr: String::new(),
            });
        }
        Mock::Android.query(r)
    }
}

#[test]
fn html_escapes_every_field_including_title() {
    let report = collect(&BadTitle, true, None).html();
    assert!(!report.contains("<script>"));
    assert!(report.contains("&lt;script&gt;&amp;&quot;&#39;"));
}

#[test]
fn independent_blockers_remain_for_mock_adb_and_fastbootd() {
    let p = demo();
    for mock in [Mock::Android, Mock::Fastbootd, Mock::Locked, Mock::Absent] {
        assert!(!collect(&mock, false, Some(&p)).compatible());
    }
    assert!(!collect(&Mock::Loader, true, Some(&p)).compatible());
    assert!(!collect(&Mock::Loader, false, None).compatible());
    assert!(collect(&Mock::Loader, false, Some(&p)).compatible());
    assert!(
        collect(&Mock::Absent, true, None)
            .html()
            .contains("не найдены")
    );
}
