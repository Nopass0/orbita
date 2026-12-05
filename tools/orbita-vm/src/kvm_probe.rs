//! Explicit Linux x86-64 system-level KVM queries, without VM creation.
//!
//! Requests match Linux UAPI `include/uapi/linux/kvm.h`. Nothing in this
//! module creates a vCPU, maps memory, opens a guest disk, or executes code.

use std::{
    ffi::{c_int, c_ulong},
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::FileTypeExt},
};

const KVM_NODE: &str = "/dev/kvm";
const KVM_API_VERSION: c_int = 12;
const KVM_GET_API_VERSION: c_ulong = 0xae00;
const KVM_CHECK_EXTENSION: c_ulong = 0xae03;
const KVM_GET_VCPU_MMAP_SIZE: c_ulong = 0xae04;
const KVM_CAP_USER_MEMORY: c_ulong = 3;
const KVM_CAP_NR_VCPUS: c_ulong = 9;
const KVM_CAP_MAX_VCPUS: c_ulong = 66;
const KVM_CAP_IMMEDIATE_EXIT: c_ulong = 136;

unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

#[derive(Debug, PartialEq, Eq)]
struct Report {
    vcpu_mapping_bytes: u32,
    user_memory: bool,
    recommended_vcpus: Option<u32>,
    max_vcpus: Option<u32>,
    immediate_exit: bool,
}

/// Open the well-known kernel device, query it and print only observed values.
/// Returns an error if this process cannot open it or its API cannot be used.
pub(super) fn run() -> Result<(), String> {
    let device = OpenOptions::new()
        .read(true)
        .write(true)
        .open(KVM_NODE)
        .map_err(|error| format!("KVM probe: could not open {KVM_NODE}: {error}"))?;
    let report = inspect_device(&device)?;
    println!(
        "KVM system API={KVM_API_VERSION}; vCPU mapping={} B; user memory={}; recommended vCPUs={:?}; max vCPUs={:?}; immediate exit={}",
        report.vcpu_mapping_bytes, report.user_memory, report.recommended_vcpus,
        report.max_vcpus, report.immediate_exit
    );
    println!("System-level observations only: no VM created and no guest executed.");
    Ok(())
}

/// Validate the file kind before any ioctl, then make only system queries.
/// A regular file cannot provide a KVM report even if it opens successfully.
fn inspect_device(device: &File) -> Result<Report, String> {
    let kind = device
        .metadata()
        .map_err(|error| format!("KVM probe: could not inspect {KVM_NODE}: {error}"))?
        .file_type();
    if !kind.is_char_device() {
        return Err(format!("KVM probe: {KVM_NODE} is not a character device"));
    }
    query(|name, request, arg| {
        // SAFETY: the File keeps the fd open. The only callers pass the three
        // KVM system ioctl numbers below, whose argument is an integer or zero;
        // none accepts a pointer and none creates, runs or changes a VM.
        let rc = unsafe { ioctl(device.as_raw_fd(), request, arg) };
        if rc < 0 {
            Err(format!("KVM probe: {name}: {}", io::Error::last_os_error()))
        } else {
            Ok(rc)
        }
    })
}

/// Apply the API-version gate and decode scalar queries using the given
/// transport. A zero result for an optional capability is not an error.
fn query(
    mut ioctl: impl FnMut(&'static str, c_ulong, c_ulong) -> Result<c_int, String>,
) -> Result<Report, String> {
    let version = ioctl("KVM_GET_API_VERSION", KVM_GET_API_VERSION, 0)?;
    if version != KVM_API_VERSION {
        return Err(format!(
            "KVM probe: expected API version {KVM_API_VERSION}, kernel returned {version}"
        ));
    }
    let mmap = ioctl("KVM_GET_VCPU_MMAP_SIZE", KVM_GET_VCPU_MMAP_SIZE, 0)?;
    if mmap <= 0 {
        return Err(format!("KVM probe: invalid vCPU mapping size: {mmap}"));
    }
    let mut cap = |id| ioctl("KVM_CHECK_EXTENSION", KVM_CHECK_EXTENSION, id);
    let user_memory = cap(KVM_CAP_USER_MEMORY)? > 0;
    let recommended_vcpus = positive(cap(KVM_CAP_NR_VCPUS)?);
    let max_vcpus = positive(cap(KVM_CAP_MAX_VCPUS)?);
    let immediate_exit = cap(KVM_CAP_IMMEDIATE_EXIT)? > 0;
    Ok(Report {
        vcpu_mapping_bytes: mmap as u32,
        user_memory,
        recommended_vcpus,
        max_vcpus,
        immediate_exit,
    })
}

/// Accept a positive Linux capability count; do not turn lack of a reported
/// limit into an inferred VM-specific limit.
fn positive(value: c_int) -> Option<u32> {
    (value > 0).then_some(value as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_known_system_queries_and_preserves_optional_counts() {
        let mut calls = Vec::new();
        let report = query(|name, request, arg| {
            calls.push((name, request, arg));
            match (request, arg) {
                (0xae00, 0) => Ok(12),
                (0xae04, 0) => Ok(4096),
                (0xae03, 3) => Ok(1),
                (0xae03, 9) => Ok(0),
                (0xae03, 66) => Ok(64),
                (0xae03, 136) => Ok(1),
                other => panic!("unexpected query {other:?}"),
            }
        }).unwrap();
        assert_eq!(calls.len(), 6);
        assert_eq!(report, Report {
            vcpu_mapping_bytes: 4096,
            user_memory: true,
            recommended_vcpus: None,
            max_vcpus: Some(64),
            immediate_exit: true,
        });
    }

    #[test]
    fn wrong_api_stops_before_other_queries() {
        let mut calls = 0;
        let error = query(|_, request, _| {
            assert_eq!(request, KVM_GET_API_VERSION);
            calls += 1;
            Ok(11)
        }).unwrap_err();
        assert_eq!(calls, 1);
        assert!(error.contains("kernel returned 11"));
    }

    #[test]
    fn rejects_invalid_size_and_preserves_transport_errors() {
        let bad_size = query(|_, request, _| match request {
            KVM_GET_API_VERSION => Ok(12),
            KVM_GET_VCPU_MMAP_SIZE => Ok(0),
            _ => panic!("capability request after invalid size"),
        }).unwrap_err();
        assert!(bad_size.contains("invalid vCPU mapping size"));
        assert_eq!(
            query(|_, _, _| Err("transport refused the ioctl".into())).unwrap_err(),
            "transport refused the ioctl"
        );
    }

    #[test]
    fn rejects_regular_file_and_propagates_non_kvm_character_device_error() {
        let ordinary = File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/src/kvm_probe.rs")).expect("crate source readable");
        assert!(inspect_device(&ordinary).unwrap_err().contains("not a character device"));
        let unrelated = File::open("/dev/null").expect("/dev/null readable");
        let error = inspect_device(&unrelated).unwrap_err();
        assert!(error.contains("KVM_GET_API_VERSION"));
    }
}
