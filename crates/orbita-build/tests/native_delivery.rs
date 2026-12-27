//! Retired runtime options must fail before building or reading any application.
use std::process::Command;

#[test]
fn old_boot_profiles_and_worker_archives_never_reach_the_builder() {
    for flags in [
        "--elf-smoke",
        "--elf-smoke sample.tgz",
        "--profile-fixture telegram sample.tgz",
        "--telegram-ready sample.tgz",
        "--v8-probe worker.tgz",
        "--v8-browser worker.tgz",
        "--v8-browser worker.tgz --telegram-native sample.tgz",
        "--telegram-ready sample.tgz --v8-browser worker.orbimg",
        "--commands cmds --v8-browser worker.tgz",
        "--v8-probe worker.orbpkg",
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_orbita-build"))
            .arg("pack-all")
            .args(flags.split_ascii_whitespace())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{flags}: {output:?}");
        assert!(output.stdout.is_empty(), "{flags}");
        let usage = String::from_utf8(output.stderr).unwrap();
        assert!(!usage.trim().is_empty());
        for old in ["--elf-smoke", "--telegram-ready", "--profile-fixture", "WORKER.tgz"] {
            assert!(!usage.contains(old), "{flags}: {usage}");
        }
    }
}
