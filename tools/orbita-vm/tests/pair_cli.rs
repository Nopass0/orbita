//! Exercise the user-facing binary and private file provisioning without QEMU.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!("orbita-pair {}-{nanos}", std::process::id())))
    }
    fn cli(&self, action: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
            .args(["pair", action])
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pair_provisions_private_disk_files_and_rejects_overwrite() {
    let lab = Directory::new();
    let created = lab.cli("init", &["--a", "phone", "--b", "arm64", "--disk", "16"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert_eq!(lab.cli("show", &[]).stdout, created.stdout);
    let a = lab.0.join("a/disk.img");
    let b = lab.0.join("b/disk.img");
    let first = fs::metadata(&a).unwrap();
    assert_ne!(first.ino(), fs::metadata(&b).unwrap().ino());
    assert_eq!(first.size(), 16 * 1024 * 1024);
    assert_eq!(first.mode() & 0o777, 0o600);
    assert!(!lab.cli("init", &[]).status.success());
    assert_eq!(fs::metadata(a).unwrap().ino(), first.ino());
}

#[test]
fn pair_checks_the_full_scenario_without_a_running_guest() {
    let lab = Directory::new();
    assert!(
        lab.cli("init", &["--profile", "profiles/mixed.json"])
            .status
            .success()
    );
    let checked = lab.cli("scenario", &["scenarios/mobile.json", "--check"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(String::from_utf8_lossy(&checked.stdout).contains("\"validated\": true"));
    assert!(!lab.0.join("run").exists());
    assert!(!lab.cli("event", &["a", "battery", "-7"]).status.success());
    assert!(!lab.cli("qmp", &["b", "quit"]).status.success());
}

#[test]
fn invalid_guest_profiles_never_create_disks() {
    let lab = Directory::new();
    for option in [
        ["--cpus", "5"],
        ["--ram", "128"],
        ["--a", "armv7"],
        ["--disk", "0"],
    ] {
        assert!(!lab.cli("init", &option).status.success());
        assert!(!lab.0.exists());
    }
}
