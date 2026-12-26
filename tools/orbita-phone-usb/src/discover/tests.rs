use super::*;
use mock::Mock;
use std::cell::RefCell;

struct Bus {
    adb: &'static str,
    loader: &'static str,
    direct: &'static str,
    calls: RefCell<Vec<&'static str>>,
}

impl Transport for Bus {
    fn query(&self, r: Request<'_>) -> Result<Response> {
        let (name, out) = match r {
            Request::Devices(Tool::Adb) => ("adb", self.adb),
            Request::Devices(Tool::Fastboot) => ("fastboot", self.loader),
            Request::SingleUsbSerial => ("usb", self.direct),
            _ => panic!("probe issued a non-listing operation"),
        };
        self.calls.borrow_mut().push(name);
        Ok(Response {
            ok: true,
            stdout: out.into(),
            stderr: String::new(),
        })
    }
}

fn bus(adb: &'static str, loader: &'static str, direct: &'static str) -> Bus {
    Bus {
        adb,
        loader,
        direct,
        calls: RefCell::new(Vec::new()),
    }
}

#[test]
fn discovery_keeps_usb_and_excludes_network_virtual_and_option_names() {
    let b = bus(
        "List of devices attached\r\nDEVICE123 device usb:1-2.3\r\nemulator-5554 device usb:1-4\n192.0.2.1:5555 device\nadb-q._adb-tls-connect._tcp device\n--argument device usb:1\n",
        "tcp:192.0.2.4 fastboot\nudp:192.0.2.1 fastboot\n001Ab_c-32 fastboot usb:1-9\n",
        "",
    );
    let out = scan(&b);
    assert_eq!(out.devices.len(), 2);
    assert_eq!(out.devices[0].state, State::Android);
    assert_eq!(out.devices[1].serial(), "001Ab_c-32");
    assert_eq!(out.issues.len(), 6);
    assert_eq!(*b.calls.borrow(), ["adb", "fastboot"]);
    assert!(one_fastboot(&b).is_err());
}

#[test]
fn windows_adb_path_omission_requires_proof_of_single_usb_transport() {
    let b = bus(
        "one device transport_id:1\ntwo device transport_id:2",
        "",
        "two\r\n",
    );
    let out = scan(&b);
    assert_eq!(out.devices.len(), 1);
    assert_eq!(out.devices[0].serial(), "two");
    assert_eq!(*b.calls.borrow(), ["adb", "usb", "fastboot"]);
    assert!(scan(&bus("one device", "", "")).devices.is_empty());
}

#[test]
fn duplicate_id_permissions_or_multiple_fastboot_never_authorize_boot() {
    for text in [
        "X fastboot usb:1\nX fastboot usb:2",
        "X fastboot\nY fastboot",
        "???????????? no permissions",
        "???? fastboot\nX fastboot",
    ] {
        assert!(one_fastboot(&bus("", text, "")).is_err());
    }
    assert!(one_fastboot(&Mock::Absent).is_err());
    assert!(one_fastboot(&Mock::Loader).is_ok());
    let same = scan(&bus("A device usb:1\nA device usb:2", "", ""));
    assert!(same.devices.is_empty());
    assert!(!same.issues.is_empty());
}

#[test]
fn unauthorized_offline_recovery_never_run_getprop() {
    let b = bus(
        "A unauthorized usb:1\nB offline usb:2\nC recovery usb:3\nD sideload usb:4",
        "",
        "",
    );
    let out = scan(&b);
    assert_eq!(out.devices.len(), 4);
    for d in &out.devices {
        assert_eq!(probe::read(&b, d).unwrap(), probe::Facts::default());
    }
    assert_eq!(*b.calls.borrow(), ["adb", "fastboot"]);
}

#[test]
fn unknown_and_malformed_usb_routes_do_not_become_targets() {
    for id in [
        "",
        "-x",
        "unknown",
        "udp:sock",
        "foo bar",
        "\n",
        "a/dir",
        "tcp:5555",
        "emulator-123",
        "adb-foo._adb-tls-connect._tcp",
        "file://path",
    ] {
        assert!(!local_id(id), "{id}");
    }
    assert!(parse_line(Tool::Fastboot, "D1 fastboot usb:1 usb:2").is_none());
    assert_eq!(
        parse_line(Tool::Adb, "T no usb:2").unwrap().state,
        State::Other
    );
}
