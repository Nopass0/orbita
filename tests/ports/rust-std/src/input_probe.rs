//! Verify console input through the raw STDIN_READ ABI.
//!
//! The automated smoke does not inject keys, so this probe reports what it
//! observed instead of failing: "received" with a QEMU sendkey driver,
//! "unavailable" without one.
pub(crate) fn verify() {
    unsafe extern "C" {
        fn orb_stdin_read(buffer: *mut u8, capacity: usize) -> i64;
    }
    let mut buffer = [0u8; 16];
    let mut received = std::vec::Vec::new();
    // Bounded poll: keys pressed before this window sit in the controller,
    // keys during it are consumed here.
    for _ in 0..3_000_000 {
        let count = unsafe { orb_stdin_read(buffer.as_mut_ptr(), buffer.len()) };
        if count > 0 {
            received.extend_from_slice(&buffer[..count as usize]);
            if received.len() >= 3 {
                break;
            }
        }
        std::hint::spin_loop();
    }
    if !received.is_empty() {
        assert!(
            received
                .iter()
                .all(|byte| *byte == b'\n' || *byte == 8 || *byte >= 0x20),
            "console bytes are printable ASCII: {received:?}"
        );
    }
    // The blocking std path compiles against the same adapter; reading it
    // without a key would never return, so only the raw ABI is exercised.
    println!(
        "upstream std: console input {}",
        if received.is_empty() { "unavailable" } else { "received" }
    );
}
