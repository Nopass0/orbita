//! Validate the shipped CLI's read-only WHP diagnostic, not guest execution.

use std::process::Command;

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
fn probing_does_not_enable_native_run() {
    let output = Command::new(env!("CARGO_BIN_EXE_orbita-vm"))
        .args(["run", "whp", "2", "384", "16", "--smoke"])
        .output()
        .expect("launch freshly linked orbita-vm");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim_end(),
        "only explicit reference backend qemu can boot; native KVM/WHP are not implemented"
    );
}
