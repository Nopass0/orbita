//! Validate the shipped CLI's read-only WHP diagnostic, not guest execution.

use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn explicit_whp_query_reports_capability_or_platform_limit() {
    let output = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .args(["probe", "whp"])
        .output()
        .expect("launch freshly linked orbita-vm");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");

    if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        assert_eq!(output.status.code(), Some(1));
        assert!(stdout.is_empty(), "{stdout:?}");
        assert_eq!(
            stderr.trim_end(),
            "WHP capability probe is available only on Windows x86-64"
        );
        return;
    }

    if output.status.success() {
        assert!(stderr.is_empty(), "{stderr:?}");
        match stdout.trim_end() {
            "backend=whp hypervisor_present=true probe_only=true" => {
                println!("ORB_WHP_QUERY_PRESENT")
            }
            "backend=whp hypervisor_present=false probe_only=true" => {
                println!("ORB_WHP_QUERY_NOT_PRESENT")
            }
            _ => panic!("unexpected successful WHP diagnostic: {stdout:?}"),
        }
        return;
    }

    assert_eq!(output.status.code(), Some(1));
    assert!(stdout.is_empty(), "{stdout:?}");
    assert_eq!(stderr.lines().count(), 1, "{stderr:?}");
    assert!(
        stderr.starts_with("could not load system WinHvPlatform.dll: ")
            || stderr.starts_with("WHvGetCapability is unavailable: "),
        "unexpected WHP failure: {stderr:?}"
    );
    assert_eq!(
        std::env::var_os("ORBITA_WHP_REQUIRE_CAPABILITY"),
        None,
        "WHP capability query was required but the system API was unavailable"
    );
    println!("ORB_WHP_SYSTEM_API_UNAVAILABLE");
}

#[test]
fn planning_does_not_enable_native_launch_or_reference_fallback() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!(
        "orbita WHP проверка {}-{stamp}", std::process::id()
    ));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let preserved = scratch.0.join("existing.img");
    fs::write(&preserved, b"unchanged\r\n").unwrap();

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orbita-vm"));
        command.current_dir(&scratch.0)
            .env("TMP", &scratch.0)
            .env("TEMP", &scratch.0)
            .env("TMPDIR", &scratch.0)
            .env("CARGO", scratch.0.join("must-not-build"))
            .env("QEMU_BIN", scratch.0.join("must-not-emulate"))
            .env("ORBITA_VM_OVMF_CODE", &preserved)
            .env("ORBITA_VM_OVMF_VARS", &preserved);
        command
    };
    let planned = command().args(["plan", "whp", "2", "384", "16"]).output().unwrap();
    assert!(planned.status.success(), "{planned:?}");
    assert!(planned.stderr.is_empty());
    assert_eq!(String::from_utf8(planned.stdout).unwrap().trim_end(),
        "validated only: backend=whp, vCPUs=2, RAM=402653184 B, disk=16777216 B");

    for backend in ["whp", "kvm"] {
        for action in ["run", "build-run"] {
            let output = command()
                .args([action, backend, "2", "384", "16", "--smoke"])
                .output()
                .expect("launch freshly linked orbita-vm");
            assert_eq!(output.status.code(), Some(1), "{action}/{backend}: {output:?}");
            assert!(output.stdout.is_empty());
            assert_eq!(
                String::from_utf8(output.stderr).unwrap().trim_end(),
                "only explicit reference backend qemu can boot; native KVM/WHP are not implemented"
            );
            assert_eq!(fs::read(&preserved).unwrap(), b"unchanged\r\n");
            assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
        }
    }
    println!("ORB_VM_NATIVE_LAUNCH_NO_FALLBACK_PASS");
}
