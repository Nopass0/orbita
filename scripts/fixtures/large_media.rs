//! Pad the existing test movie without creating new video or sound.
//! Regular RIFF readers skip JUNK. The resulting file requires 29 reads
//! of at most 256 KiB each.
pub fn avi() -> Vec<u8> {
    let mut bytes = include_bytes!("../../crates/orbita-ui/src/apps/video/spiral.avi").to_vec();
    let padding = 7 * 1024 * 1024u32;
    bytes.extend_from_slice(b"JUNK");
    bytes.extend_from_slice(&padding.to_le_bytes());
    bytes.resize(bytes.len() + padding as usize, 0);
    let size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}
