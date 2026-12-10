//! Exercise the SmallVec `write` feature against Orbita's genuine standard library.

use smallvec::SmallVec;
use std::io::{self, Write};

/// Check the bytes, allocation transition and non-mutating capacity error.
pub(super) fn verify() -> io::Result<()> {
    let mut text = SmallVec::<[u8; 4]>::new();
    text.write_all(b"Ru")?;
    assert!(!text.spilled());
    text.write_all("ст".as_bytes())?;
    assert!(text.spilled());
    assert_eq!(text.as_slice(), "Ruст".as_bytes());
    assert!(text.try_reserve(usize::MAX).is_err());
    assert_eq!(text.as_slice(), "Ruст".as_bytes());
    text.truncate(2);
    text.shrink_to_fit();
    assert!(!text.spilled());
    assert_eq!(text.as_slice(), b"Ru");
    println!("upstream std: SmallVec Write, heap spill and capacity rejection passed");
    Ok(())
}
