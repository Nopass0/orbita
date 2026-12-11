//! Encode opaque RGB8 captures as PNG with bounded uncompressed zlib blocks.

use alloc::vec::Vec;

use super::{CaptureError, RegionImage};
use crate::gfx::bitmap::crc32;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const STORED_LIMIT: usize = u16::MAX as usize;
const ADLER_MODULUS: u32 = 65_521;

impl RegionImage {
    // Valid RegionImage values already satisfy the capture dimension/byte
    // limits, so the stored-block layout cannot overflow these calculations.
    pub(crate) fn encoded_png_len(&self) -> usize {
        let scanlines = self.rgb.len() + self.height;
        PNG_SIGNATURE.len() + 13 + 3 * 12
            + 6 + scanlines + 5 * scanlines.div_ceil(STORED_LIMIT)
    }

    /// Encode the crop as an opaque, non-interlaced RGB8 PNG.
    ///
    /// Uses DEFLATE stored blocks for a predictable single output allocation,
    /// not for compression. Does not touch the filesystem. Returns
    /// `CaptureError::Allocation` if the exact output space cannot be
    /// reserved; the original capture remains unchanged.
    pub fn encode_png(&self) -> Result<Vec<u8>, CaptureError> {
        let scanline_bytes = self.rgb.len() + self.height;
        let blocks = scanline_bytes.div_ceil(STORED_LIMIT);
        // zlib header, one stored header per block, scanlines, Adler-32.
        let zlib_bytes = 2 + blocks * 5 + scanline_bytes + 4;
        // Signature and standard IHDR / IDAT / IEND chunk envelopes.
        let output_bytes = self.encoded_png_len();
        let mut out = Vec::new();
        out.try_reserve_exact(output_bytes).map_err(|_| CaptureError::Allocation)?;
        out.extend_from_slice(PNG_SIGNATURE);
        chunk(&mut out, *b"IHDR", 13, |out| {
            out.extend_from_slice(&(self.width as u32).to_be_bytes());
            out.extend_from_slice(&(self.height as u32).to_be_bytes());
            out.extend_from_slice(&[8, 2, 0, 0, 0]); // RGB8, no interlace.
        });
        chunk(&mut out, *b"IDAT", zlib_bytes, |out| {
            out.extend_from_slice(&[0x78, 0x01]); // zlib, no dictionary.
            let mut pixels = self.rgb.chunks_exact(self.width * 3)
                .flat_map(|row| core::iter::once(0).chain(row.iter().copied()));
            let mut left = scanline_bytes;
            let (mut s1, mut s2) = (1u32, 0u32);
            while left != 0 {
                let count = left.min(STORED_LIMIT);
                left -= count;
                out.push(u8::from(left == 0)); // stored block, byte-aligned.
                let len = count as u16;
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(&(!len).to_le_bytes());
                for pixel in pixels.by_ref().take(count) {
                    out.push(pixel);
                    s1 = (s1 + u32::from(pixel)) % ADLER_MODULUS;
                    s2 = (s2 + s1) % ADLER_MODULUS;
                }
            }
            out.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
        });
        chunk(&mut out, *b"IEND", 0, |_| {});
        debug_assert_eq!(out.len(), output_bytes);
        Ok(out)
    }
}

fn chunk(out: &mut Vec<u8>, kind: [u8; 4], bytes: usize, body: impl FnOnce(&mut Vec<u8>)) {
    out.extend_from_slice(&(bytes as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&kind);
    body(out);
    debug_assert_eq!(out.len() - start, bytes + 4);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}
