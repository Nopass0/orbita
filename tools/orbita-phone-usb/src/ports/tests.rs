use super::*;
use crate::{discover::mock::Mock, report};

#[test]
fn pnp_ids_are_sanitized_and_scoped_even_across_translated_labels() {
    let entries = pnp::scan(
        r"ИД экземпляра: USB\VID_18D1&PID_4EE7&MI_01\PRIVATE1234
Аппаратные ID:
    USB\VID_18D1&PID_4EE7&REV_0444&MI_01
    USB\VID_18D1&PID_4EE7&MI_01
Совместимые:
    USB\Class_ff&SubClass_42&Prot_01
    USB\Class_ff&SubClass_42

Instance ID: USB\VID_18D1&PID_4EE7&MI_00\PRIVATE1234
    USB\Class_06&SubClass_01&Prot_01

Instance ID: USB\VID_1234&PID_2111\PRIVATE9999
    USB\Class_FF&SubClass_42&Prot_03

Instance ID: USB\VID_1234&PID_2112\KEYBOARD
    USB\Class_03&SubClass_01&Prot_01
",
    )
    .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].interfaces, ["Fastboot"]);
    assert_eq!(entries[1].vid_pid, "18D1:4EE7");
    assert_eq!(entries[1].interfaces, ["ADB", "PTP / MTP"]);
    let report = report::passive(entries, false, None);
    assert!(!report.compatible());
    for s in [report.html(), serde_json::to_string(&report).unwrap()] {
        assert!(s.contains("18D1:4EE7"));
        assert!(!s.contains("PRIVATE"));
        assert!(!s.contains("KEYBOARD"));
    }
}

#[test]
fn pnp_unknown_and_unrelated_interfaces_do_not_grant_access() {
    let data = r"USB\VID_18D1&PID_4EE7
    USB\Class_03&SubClass_01&Prot_02

    USB\Class_FF&SubClass_42&Prot_03
USB\VID_1234&PID_12345
    USB\Class_FF&SubClass_42&Prot_01
USB\VID_04E8&PID_1111
   USB\Class_FF&SubClass_42&Prot_013
USB\VID_0000&PID_0111
    USB\Class_FF&SubClass_42&Prot_01";
    assert!(pnp::scan(data).unwrap().is_empty());
    assert!(pnp::scan(&"x".repeat(8193)).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn sysfs_uses_descriptor_fields_only_and_ignores_unrelated_hid_and_broken_entries() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let tmp = std::env::temp_dir().join(format!(
        "orbita-sysfs-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&tmp).unwrap();
    for (name, v, p, c, s, r) in [
        ("1-1", "2717", "ff48", "06", "01", "01"),
        ("1-2", "04e8", "1111", "03", "01", "01"),
        ("1-2.1", "ff01", "0123", "ff", "42", "01"),
        ("1-2.2", "evil", "1234", "ff", "42", "03"),
        ("1-2.3", "0e8d", "0123", "ff", "00", "00"),
    ] {
        let d = tmp.join(name);
        let i = d.join(format!("{name}:1.0"));
        fs::create_dir_all(&i).unwrap();
        fs::write(d.join("idVendor"), v).unwrap();
        fs::write(d.join("idProduct"), p).unwrap();
        fs::write(d.join("serial"), "PRIVATE").unwrap();
        fs::write(i.join("bInterfaceClass"), c).unwrap();
        fs::write(i.join("bInterfaceSubClass"), s).unwrap();
        fs::write(i.join("bInterfaceProtocol"), r).unwrap();
    }
    let list = linux::scan(&tmp).unwrap();
    fs::remove_dir_all(&tmp).unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].vendor, "MediaTek");
    assert_eq!(list[1].vendor, "Xiaomi");
    assert_eq!(list[2].interfaces, ["ADB"]);
    assert!(!serde_json::to_string(&list).unwrap().contains("PRIVATE"));
    assert!(linux::scan(&tmp).is_err());
}

#[test]
fn no_hardware_probe_for_mock_or_when_a_device_was_already_identified() {
    let mut sim = report::collect(&Mock::Absent, true, None);
    sim.add_hints_if_empty(|| panic!("mock cannot probe real hardware"));
    let mut found = report::collect(&Mock::Android, false, None);
    found.add_hints_if_empty(|| panic!("confirmed adb does not need fallback"));
    let mut absent = report::collect(&Mock::Absent, false, None);
    absent.add_hints_if_empty(|| Ok(sample()));
    assert!(absent.html().contains("18D1:4EE7"));
    assert!(!absent.compatible());
}
