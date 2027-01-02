//! Unmodified public release. Read only the explicitly supplied pinned file.
//! The host runs Orbita's checked model. A separate test boots the guests.
use super::*;
use alloc::format;
use sha2::{Digest, Sha256};

fn original() -> Vec<u8> {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_LIGHT_METER_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 12_433);
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861"
    );
    bytes
}

fn sample(t: u64, lux: u32) -> SensorSample {
    SensorSample::new(7, t, None, Some(lux)).unwrap()
}

#[test]
#[ignore = "requires the original LightMeter 1.0 build-1 APK"]
fn light_meter_runs_the_real_startup_listeners_and_math_without_a_host_sensor() {
    let mut pkg = Package::inspect(original()).unwrap();
    assert_eq!(pkg.info().id, "app.lightmeter");
    pkg.installable().unwrap();
    assert!(pkg.requests_sensors());
    pkg.grant_sensors(Some(sample(0, 430).source()));
    let mut app = pkg.launch().unwrap();
    assert!(app.keeps_screen_on());
    assert!(app.sensor_changed(sample(500, 430)).unwrap());
    assert_eq!(app.views()[1].text, "430");
    assert_eq!(app.views()[3].text, "Good for reading / office");
    assert_eq!(app.views()[4].progress(), Some((527, 1000)));
    assert_eq!(app.views()[5].text, "EV 7.4 (ISO 100)");
    assert!(app.sensor_changed(sample(1000, 3)).unwrap());
    assert_eq!(app.views()[1].text, "302");
    assert_eq!(app.views()[5].text, "EV 6.9 (ISO 100)");
    app.click(8).unwrap();
    assert_eq!(app.views()[8].text, "Resume");
    assert!(app.sensor_changed(sample(1500, 33_000)).unwrap());
    assert_eq!(app.views()[1].text, "302");
    assert_eq!(app.views()[6].text, "Min 3.0  ·  Max 33,000 lux");
    app.click(8).unwrap();
    assert!(app.sensor_changed(sample(2000, 400)).unwrap());
    assert_eq!(app.views()[1].text, "7,198");
    app.click(9).unwrap();
    assert_eq!(app.views()[6].text, "");
    assert!(app.sensor_changed(sample(2500, 100)).unwrap());
    assert_eq!(app.views()[6].text, "Min 100  ·  Max 100 lux");
    assert!(app.pause().unwrap());
    assert!(!app.keeps_screen_on());
    assert!(!app.sensor_access());
    assert!(app.resume_foreground().unwrap());
    assert!(!app.sensor_changed(sample(3500, 700)).unwrap());
    assert_eq!(app.views()[1].text, "5,069");
}

#[test]
#[ignore = "requires the original LightMeter 1.0 build-1 APK"]
fn light_meter_can_handle_an_absent_or_denied_source() {
    let mut app = Package::inspect(original()).unwrap().launch().unwrap();
    assert!(!app.sensor_access());
    assert!(!app.sensor_changed(sample(500, 430)).unwrap());
    assert_eq!(app.views()[3].text, "This phone has no light sensor.");
    for i in [8, 9] {
        assert!(!app.views()[i].interactive);
        assert!(app.click(i).is_err());
    }
}
