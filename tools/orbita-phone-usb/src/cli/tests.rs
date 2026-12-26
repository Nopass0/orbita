use super::*;

fn args(s: &str) -> Result<Args> {
    parse(s.split_ascii_whitespace().map(OsString::from))?.ok_or(INVALID)
}

#[test]
fn diagnostic_mode_never_becomes_an_action() {
    for s in [
        "scan --mock loader --platform-tools /tmp/tools",
        "scan --image disk.img",
        "scan --mock camera",
        "scan --mock loader --mock android",
        "scan --flash true",
        "scan --json index.exe",
        "scan --html x.json",
        "boot --yes true",
        "boot --mock loader",
        "check --mock android",
        "verify --image boot.img",
        "flash boot.img",
        "unlock",
        "erase",
        "scan --html --json",
        "scan --json out.json --json other.json",
        "scan --html report.txt:payload.html",
    ] {
        assert!(args(s).is_err(), "{s}");
    }
    assert!(parse(Vec::<OsString>::new()).unwrap().is_none());
    assert!(parse(["--help".into()]).unwrap().is_none());
    assert_eq!(
        args("scan --json report.json --html phone.html").unwrap().mode,
        Mode::Scan
    );
}

#[test]
fn signed_kit_arguments_are_complete_and_distinct() {
    let flags = "--profile board.json --signature board.sig --key owner.der --pin abc --image boot.img";
    for mode in ["verify", "check", "boot"] {
        let command = format!("{mode} {flags}");
        let parsed = args(&command).unwrap();
        assert!(parsed.input.is_some());
        assert!(parsed.simulation.is_none());
        for key in ["--profile", "--signature", "--key", "--pin", "--image"] {
            assert!(args(&command.replace(key, "--unknown")).is_err());
        }
    }
    assert!(args(&format!("boot {flags} --html report.html")).is_err());
    assert!(args(&format!("verify {flags} --platform-tools tools")).is_err());
}

#[test]
fn usb_only_mode_cannot_receive_an_sdk_or_a_boot_package() {
    assert_eq!(
        args("usb --mock multiple --html local.html").unwrap().mode,
        Mode::Usb
    );
    for command in [
        "usb --mock loader",
        "usb --platform-tools foo",
        "usb --image boot.img",
        "usb --key issuer",
    ] {
        assert!(args(command).is_err());
    }
}

#[test]
fn inspecting_the_tree_is_an_independent_offline_operation() {
    let parsed = args("inspect-dtb --dtb abc.dtb --json board.json").unwrap();
    assert_eq!(parsed.mode, Mode::InspectDtb);
    assert!(parsed.tools.is_none() && parsed.input.is_none() && parsed.simulation.is_none());
    for bad in [
        "inspect-dtb",
        "inspect-dtb --dtb a --dtb b",
        "inspect-dtb --dtb x --mock loader",
        "inspect-dtb --dtb x --profile board.json",
        "inspect-dtb --dtb x --platform-tools tools",
        "inspect-dtb --dtb x --image android.img",
        "inspect-dtb --dtb x --json current.html",
        "scan --dtb x",
        "boot --dtb x",
    ] {
        assert!(args(bad).is_err(), "{bad}");
    }
}
