//! Content-based routing for the bounded PNG and baseline JPEG adapters.

use super::{
    jpeg,
    pixels::{self, ImagePixels, MAX_INPUT},
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8";

/// Decode a supported image from its bytes, never from a path or suffix.
/// A recognized but invalid image returns the corresponding decoder error;
/// it is not retried as another format.
pub(super) fn decode(encoded: &[u8], max_pixels: u64) -> Result<ImagePixels, &'static str> {
    if encoded.len() > MAX_INPUT {
        return Err("image input too large");
    }
    if encoded.starts_with(PNG) {
        pixels::decode(encoded, max_pixels)
    } else if encoded.starts_with(JPEG) {
        jpeg::decode(encoded, max_pixels)
    } else {
        Err("unsupported image signature")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NEUTRAL_JPEG, SMALL_PNG, pixels::PixelLayout};

    #[test]
    fn routes_signatures_without_a_filename_and_keeps_format_errors() {
        let rgb = decode(SMALL_PNG, 6).unwrap();
        assert_eq!((rgb.width, rgb.height, rgb.layout), (3, 2, PixelLayout::Rgb));
        let gray = decode(NEUTRAL_JPEG, 64).unwrap();
        assert_eq!((gray.width, gray.height, gray.samples.len()), (8, 8, 192));
        assert_eq!(decode(b"UNSUPPORTED", 64), Err("unsupported image signature"));
        assert_eq!(decode(JPEG, 64), Err("incomplete JPEG"));
        assert!(decode(PNG, 64).is_err());
        assert_eq!(decode(&vec![0; MAX_INPUT + 1], 64), Err("image input too large"));
    }
}
