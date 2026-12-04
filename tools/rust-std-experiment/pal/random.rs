//! This target has no usable entropy source yet.

/// Fail explicitly instead of claiming predictable bytes provide entropy.
pub fn fill_bytes(_: &mut [u8]) {
    panic!("Orbita std experiment does not provide randomness");
}
