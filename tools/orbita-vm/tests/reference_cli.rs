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

#[test]
fn missing_kvm_is_reported_without_a_successful_probe() {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64"))
        || !matches!(
            std::fs::symlink_metadata("/dev/kvm"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    {
        return;
    }

    let probe = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .args(["probe", "kvm"])
        .output()
        .expect("run explicit KVM probe");
    assert!(!probe.status.success());
    assert!(probe.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&probe.stderr).contains("could not open /dev/kvm"),
        "{:?}",
        probe.stderr
    );

    let plan = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .args(["plan", "kvm", "2", "384", "16"])
        .output()
        .expect("run offline KVM profile validation");
    assert!(plan.status.success(), "{:?}", plan.stderr);
    assert!(plan.stderr.is_empty());
    assert!(String::from_utf8_lossy(&plan.stdout)
        .contains("validated only: backend=kvm, vCPUs=2, RAM=402653184 B, disk=16777216 B"));
}
