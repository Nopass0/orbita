//! Verify argv and environment from the PROCESS_START ABI.
pub(crate) fn verify() {
    let args: Vec<String> = std::env::args().collect();
    assert!(!args.is_empty(), "argv[0] is present");
    assert!(args.iter().any(|arg| arg.contains("std-demo")), "package name in argv");
    assert!(std::env::args_os().len() == args.len());

    let variables: Vec<(String, String)> = std::env::vars().collect();
    assert!(variables.iter().any(|(key, value)| key == "PWD" && value == "/"));
    assert_eq!(std::env::var("PWD").as_deref(), Ok("/"));
    assert!(std::env::var("ORBITA_MISSING_VARIABLE").is_err());
    assert!(std::env::vars().any(|(key, _)| key == "PWD"));

    // Cross-check the Rust view against the raw ABI section.
    unsafe extern "C" {
        fn orb_process_start(section: u64, buffer: *mut u8, capacity: u64) -> u64;
    }
    let mut buffer = [0u8; 128];
    let copied = unsafe { orb_process_start(0, buffer.as_mut_ptr(), buffer.len() as u64) };
    assert!(copied > 0 && copied != u64::MAX);
    let first = buffer[..copied as usize]
        .split(|byte| *byte == 0)
        .next()
        .expect("argv[0] field");
    assert_eq!(args[0].as_bytes(), first);

    let needed = unsafe { orb_process_start(1, core::ptr::null_mut(), 0) };
    assert!(needed > 0 && needed != u64::MAX);
    assert!(unsafe { orb_process_start(1, buffer.as_mut_ptr(), 1) } == u64::MAX);

    // Process-local overrides on top of the immutable startup environment.
    unsafe { std::env::set_var("ORBITA_TEST_OVERRIDE", "value") };
    assert_eq!(std::env::var("ORBITA_TEST_OVERRIDE").as_deref(), Ok("value"));
    unsafe { std::env::remove_var("ORBITA_TEST_OVERRIDE") };
    assert!(std::env::var("ORBITA_TEST_OVERRIDE").is_err());
    unsafe { std::env::remove_var("PWD") };
    assert!(std::env::var("PWD").is_err());
    unsafe { std::env::set_var("PWD", "/") };

    // The process cwd prefixes relative filesystem paths.
    let original = std::env::current_dir().unwrap();
    std::env::set_current_dir("/home").unwrap();
    assert_eq!(std::env::current_dir().unwrap(), std::path::Path::new("/home"));
    std::fs::write("cwd-probe.txt", b"relative").unwrap();
    assert!(std::fs::exists("/home/cwd-probe.txt").unwrap());
    assert_eq!(std::fs::read("cwd-probe.txt").unwrap(), b"relative");
    std::fs::remove_file("cwd-probe.txt").unwrap();
    std::env::set_current_dir(&original).unwrap();
    assert_eq!(std::env::current_dir().unwrap(), original);
    assert!(std::env::set_current_dir("/missing-cwd-fixture").is_err());
    println!("upstream std: env overrides and process cwd passed");
    println!("upstream std: argv and environment from PROCESS_START passed");
}

/// Separate path normalization from the startup argv/env regression.
pub(crate) fn verify_canonicalize() -> std::io::Result<()> {
    use std::{env, fs, io, path::Path};
    assert!(Path::new("/").is_absolute() && !Path::new("relative").is_absolute());
    let original = env::current_dir()?;
    env::set_current_dir("/home")?;
    fs::write("canonical-probe.txt", b"relative")?;
    for (input, expected) in [
        ("canonical-probe.txt", b"/home/canonical-probe.txt".as_slice()),
        ("./canonical-probe.txt", b"/home/canonical-probe.txt".as_slice()),
        ("/home//./canonical-probe.txt", b"/home/canonical-probe.txt".as_slice()),
        (".", b"/home".as_slice()),
    ] {
        let resolved = Path::new(input).canonicalize().inspect_err(|e| {
            eprintln!("canonicalize fixture at {input:?}: {e:?}");
        })?;
        assert!(resolved.is_absolute(), "canonicalize {input:?} was not absolute");
        assert_eq!(resolved.as_os_str().as_encoded_bytes(), expected, "canonicalize {input:?}");
    }
    for input in ["missing-relative-probe", ""] {
        assert_eq!(Path::new(input).canonicalize().unwrap_err().kind(), io::ErrorKind::NotFound);
    }
    fs::remove_file("canonical-probe.txt")?;
    env::set_current_dir(original)?;
    println!("upstream std: relative canonicalize returns an absolute path");
    Ok(())
}
