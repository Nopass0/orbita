//! WAT assembler for the Orbita guest. One fresh bounded WebAssembly
//! instance per invocation. No host imports, paths or file access.
#![deny(unsafe_op_in_unsafe_fn)]
use std::sync::atomic::{AtomicU8, Ordering};

const LIMIT: usize = 32768;
static INPUT: [AtomicU8; LIMIT] = [const { AtomicU8::new(0) }; LIMIT];

/// The caller copies UTF-8 into the linear memory before entering assemble.
#[unsafe(no_mangle)]
pub extern "C" fn input() -> *const AtomicU8 {
    INPUT.as_ptr()
}

/// Low 32 bits are an address, high 31 bits a length. Bit 63 marks an error.
/// The entire instance, including the return value, is dropped after copyout.
#[unsafe(no_mangle)]
pub extern "C" fn assemble(size: u32) -> u64 {
    let result = INPUT
        .get(..size as usize)
        .ok_or_else(|| "WAT source too long".to_string())
        .and_then(|part| {
            String::from_utf8(part.iter().map(|b| b.load(Ordering::Relaxed)).collect())
                .map_err(|_| "invalid UTF-8".to_string())
        })
        .and_then(|source| wat::parse_str(source).map_err(|e| e.to_string()));
    let (data, error) = match result {
        Ok(data) => (data, false),
        Err(message) => (message.into_bytes(), true),
    };
    let result = data.leak();
    (u64::from(error) << 63) | ((result.len() as u64) << 32) | result.as_ptr() as u32 as u64
}
