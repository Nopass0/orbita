//! Exercise the CLI's policy without requiring QEMU or an Orbita build.

use std::process::Command;

#[test]
fn invalid_profiles_and_unknown_backend_options_fail_before_staging() {
    for (args, expected) in [
        (
            ["run", "kvm", "4", "512", "32", "--smoke"],
            "only explicit reference backend",
        ),
        (["run", "qemu", "65", "512", "32", "--smoke"], "vCPU count"),
        (["run", "qemu", "4", "128", "32", "--smoke"], "guest memory"),
        (
            ["run", "qemu", "4", "512", "65537", "--smoke"],
            "virtual disk",
        ),
        (
            ["run", "qemu", "4", "512", "32", "--add-host-devices"],
            "orbita-vm probe",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
    }
}
