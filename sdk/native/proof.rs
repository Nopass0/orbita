//! One freestanding Orbita entry point. No Linux process startup or libc.
#![no_std]

extern "C" {
    fn orb_stdout_ascii(data: *const u8, len: usize) -> i32;
}

#[no_mangle]
pub extern "C" fn orb_app_main() -> i32 {
    let line = b"Hello from native Rust";
    // SAFETY: the SDK reads at most line.len() bytes before returning.
    if unsafe { orb_stdout_ascii(line.as_ptr(), line.len()) } != 0 {
        return 1;
    }
    42
}
