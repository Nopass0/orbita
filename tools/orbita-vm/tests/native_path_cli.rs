//! File names use the host representation; command words remain text.

#![cfg(unix)]

use std::{
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);

impl Scratch {
    /// Creates a fresh directory for this process's disposable test image.
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("orbita-vm-path-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn new_disk_preserves_native_filename_and_does_not_replace_existing_disk() {
    let temp = Scratch::new();
    let path = temp.0.join(OsString::from_vec(b"guest-\xff.img".to_vec()));
    let launch = || {
        Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
            .arg("new-disk")
            .arg(&path)
            .arg("1")
            .output()
            .unwrap()
    };

    let first = launch();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(fs::metadata(&path).unwrap().len(), 1024 * 1024);
    assert!(!temp.0.join("guest-\u{fffd}.img").exists());
    fs::write(&path, b"preserve the existing host file").unwrap();

    let repeat = launch();
    assert!(!repeat.status.success());
    assert!(String::from_utf8_lossy(&repeat.stderr).contains("could not create disk"));
    assert_eq!(fs::read(path).unwrap(), b"preserve the existing host file");
}

#[test]
fn native_non_unicode_is_rejected_as_a_number_without_creating_an_image() {
    let temp = Scratch::new();
    let path = temp.0.join("not-created.img");
    let result = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .arg("new-disk")
        .arg(&path)
        .arg(OsString::from_vec(vec![0xff]))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid disk MiB"));
    assert!(!path.exists());
}

#[test]
fn native_non_unicode_is_rejected_as_a_command_without_panicking() {
    let result = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .arg(OsString::from_vec(vec![0xff]))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("expected text"));
}
