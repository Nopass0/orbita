//! Synchronous child execution through the PROCESS_SPAWN ABI.
pub(crate) fn verify() {
    unsafe extern "C" {
        fn orb_process_spawn(
            path: *const u8,
            path_len: usize,
            arguments: *const u8,
            arguments_len: usize,
        ) -> i64;
    }
    let path = b"/pkg/std-exit.orbpkg";
    let arguments = b"std-exit\0--probe\0";
    let code = unsafe {
        orb_process_spawn(path.as_ptr(), path.len(), arguments.as_ptr(), arguments.len())
    };
    assert_eq!(code, 37, "the spawned std-exit reports its exit code");

    let missing = b"/pkg/does-not-exist.orbpkg";
    let failed = unsafe {
        orb_process_spawn(missing.as_ptr(), missing.len(), core::ptr::null(), 0)
    };
    assert!(failed < 0, "a missing package is an error");

    // The parent's environment and heap survive the child's image swap.
    assert_eq!(std::env::var("PWD").as_deref(), Ok("/"));
    let grown = vec![0x5a_u8; 100_000];
    assert!(grown.iter().all(|byte| *byte == 0x5a));

    // std::process::Command uses the same synchronous spawn.
    use std::process::Command;
    let status = Command::new("std-exit").arg("--probe").status().unwrap();
    assert_eq!(status.code(), Some(37));
    assert!(!status.success());
    assert!(Command::new("does-not-exist").status().is_err());

    let captured = Command::new("std-exit").output().unwrap();
    assert_eq!(captured.status.code(), Some(37));
    let text = String::from_utf8_lossy(&captured.stdout);
    assert!(text.contains("allocation, growth, release and exhaustion passed"), "{text}");
    assert!(captured.stderr.is_empty());
    println!("upstream std: PROCESS_SPAWN child exit code and parent restore passed");
}
