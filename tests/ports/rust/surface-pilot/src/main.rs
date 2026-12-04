#![no_std]
#![no_main]

//! Trusted fixture outside the normal delivery image. Its bounded stdout
//! record is consumed only by the experimental boot path, not a GUI ABI.

/// Emit a 12×8 indexed frame only from the separate ring-3 SDK executable.
/// Returns 41 for the frame and zero in the legacy ring-0 boot pass.
fn run_fixture() -> i32 {
    let cs: u16;
    // SAFETY: reading CS does not modify registers other than the output.
    unsafe { core::arch::asm!("mov {0:x}, cs", out(reg) cs, options(nomem, nostack, preserves_flags)); }
    if cs & 3 != 3 {
        return 0;
    }

    let mut record = [b'0'; 96];
    for (i, index) in record.iter_mut().enumerate() {
        let (x, y) = (i % 12, i / 12);
        *index = b'0' + ((x / 3 + 2 * (y / 2)) % 4) as u8;
    }
    let Ok(record) = core::str::from_utf8(&record) else { return 1 };
    orbita_sdk::println!("surface-pilot-v1:{record}");
    // This is an opt-in diagnostic understood only by the test kernel
    // while armed. Reuse the SDK's register and request-block convention.
    let status = orbita_sdk::abi::call(0x1002, 0, 0, 0, 0);
    if status == 0 {
        orbita_sdk::println!("surface-live-pilot: guest resumed its original main");
    }
    41
}

orbita_sdk::entry! {
    fn main() -> i32 { run_fixture() }
}
