#![no_std]
#![no_main]

//! Trusted fixture outside the normal delivery image. The live proof uses
//! a bounded binary request; the older after-exit proof retains a text fallback.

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
    let submit = orbita_sdk::abi::call(0x1003, record.as_ptr() as u64, record.len() as u64, 0, 0);
    if submit == 4 {
        // The separate, legacy after-exit proof has no armed live slot.
        let Ok(record) = core::str::from_utf8(&record) else { return 1 };
        orbita_sdk::println!("surface-pilot-v1:{record}");
    } else if submit != 0 {
        return 2;
    } else {
        let duplicate = orbita_sdk::abi::call(0x1003, record.as_ptr() as u64, record.len() as u64, 0, 0);
        if duplicate != 5 { return 3; }
        // Submission is armed, but the input belongs only to the resumed
        // interval, not to the original entry into this same mapping.
        if orbita_sdk::abi::call(0x1004, 0, 0, 0, 0) != 4 { return 7; }
    }
    // This is an opt-in diagnostic understood only by the test kernel
    // while armed. Reuse the SDK's register and request-block convention.
    let status = orbita_sdk::abi::call(0x1002, 0, 0, 0, 0);
    if status == 0 {
        if orbita_sdk::abi::call(0x1003, record.as_ptr() as u64, record.len() as u64, 0, 0) != 4 {
            return 4;
        }
        // Present only in the separately enabled boot-key diagnostic.
        let bad = orbita_sdk::abi::call(0x1004, 0, 0, 0, 1);
        if bad != 4 && bad != 5 { return 8; }
        let scalar = orbita_sdk::abi::call(0x1004, 0, 0, 0, 0);
        if scalar != 4 {
            if bad != 5 { return 8; }
            orbita_sdk::println!("surface-live-pilot: input armed only on resume; bad argument rejected");
            if orbita_sdk::abi::call(0x1004, 0, 0, 0, 0) != 0 { return 5; }
            if scalar == 0 {
                orbita_sdk::println!("surface-live-pilot: guest had no key");
            } else {
                let Ok(value) = u32::try_from(scalar) else { return 6 };
                if !char::from_u32(value).is_some_and(|c| !c.is_control()) { return 6; }
                orbita_sdk::println!("surface-live-pilot: guest consumed key scalar={value}");
            }
        }
        orbita_sdk::println!("surface-live-pilot: guest resumed its original main");
    }
    41
}

orbita_sdk::entry! {
    fn main() -> i32 { run_fixture() }
}
