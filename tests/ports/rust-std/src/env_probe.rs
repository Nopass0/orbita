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
    println!("upstream std: argv and environment from PROCESS_START passed");
}
