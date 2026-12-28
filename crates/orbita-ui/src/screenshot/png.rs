//! Encode opaque RGB8 captures as PNG with bounded zlib output.

use alloc::{boxed::Box, vec::Vec};
use miniz_oxide::deflate::core::{CompressorOxide, TDEFLFlush, TDEFLStatus, compress_to_output};

use super::{CaptureError, RegionImage};
use crate::gfx::bitmap::crc32;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const PNG_OVERHEAD: usize = PNG_SIGNATURE.len() + 13 + 3 * 12;
const STORED_LIMIT: usize = u16::MAX as usize;
const ADLER_MODULUS: u32 = 65_521;

impl RegionImage {
    // Valid RegionImage values already satisfy the capture dimension/byte
    // limits, so the stored-block layout cannot overflow these calculations.
    fn encoded_png_len(&self) -> usize {
        let scanlines = self.rgb.len() + self.height;
        PNG_OVERHEAD + 6 + scanlines + 5 * scanlines.div_ceil(STORED_LIMIT)
    }

    fn start_png(&self, output_bytes: usize) -> Result<Vec<u8>, CaptureError> {
        let mut out = Vec::new();
        out.try_reserve_exact(output_bytes).map_err(|_| CaptureError::Allocation)?;
        out.extend_from_slice(PNG_SIGNATURE);
        chunk(&mut out, *b"IHDR", 13, |out| {
            out.extend_from_slice(&(self.width as u32).to_be_bytes());
            out.extend_from_slice(&(self.height as u32).to_be_bytes());
            out.extend_from_slice(&[8, 2, 0, 0, 0]); // RGB8, no interlace.
        });
        Ok(out)
    }

    /// Keep the inexpensive stored path for small selections. For larger
    /// images try compression, retaining the stored representation if smaller.
    pub(crate) fn encode_bounded_png(&self, limit: usize) -> Result<Vec<u8>, CaptureError> {
        let stored = self.encoded_png_len();
        if stored <= 1024 * 1024 && stored <= limit {
            return self.encode_png();
        }
        match self.compressed_png(limit.min(stored - 1)) {
            Err(CaptureError::TooLarge) if stored <= limit => self.encode_png(),
            result => result,
        }
    }

    /// Feed one Sub-filtered scanline at a time. Keep room for the IDAT
    /// checksum and IEND on every write, including the final zlib flush.
    fn compressed_png(&self, limit: usize) -> Result<Vec<u8>, CaptureError> {
        if limit < PNG_OVERHEAD {
            return Err(CaptureError::TooLarge);
        }
        let mut out = self.start_png(limit.min(16 * 1024))?;
        let length_at = out.len();
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(b"IDAT");
        let row = self.width * 3;
        let mut line = Vec::new();
        line.try_reserve_exact(row + 1).map_err(|_| CaptureError::Allocation)?;
        line.resize(row + 1, 0);
        line[0] = 1; // PNG Sub, with the left pixel reset at every row.
        // Keep the compressor's 64 KiB LZ buffer off the desktop call stack.
        let mut encoder = Box::<CompressorOxide>::default();
        encoder.set_format_and_level(miniz_oxide::DataFormat::Zlib, 1);
        for (y, pixels) in self.rgb.chunks_exact(row).enumerate() {
            line[1..4].copy_from_slice(&pixels[..3]);
            for ((dst, &value), &left) in line[4..].iter_mut().zip(&pixels[3..]).zip(pixels) {
                *dst = value.wrapping_sub(left);
            }
            let (flush, expected) = if y + 1 == self.height {
                (TDEFLFlush::Finish, TDEFLStatus::Done)
            } else {
                (TDEFLFlush::None, TDEFLStatus::Okay)
            };
            let mut error = None;
            let (status, consumed) = compress_to_output(&mut encoder, &line, flush, |bytes| {
                let total = out.len() + bytes.len() + 4 + 12;
                if total > limit {
                    error = Some(CaptureError::TooLarge);
                    return false;
                }
                if total > out.capacity() {
                    let target = total.next_power_of_two().min(limit);
                    if out.try_reserve_exact(target - out.len()).is_err() {
                        error = Some(CaptureError::Allocation);
                        return false;
                    }
                }
                out.extend_from_slice(bytes);
                true
            });
            if let Some(error) = error {
                return Err(error);
            }
            if status != expected || consumed != line.len() {
                return Err(CaptureError::Frame);
            }
        }
        let payload_len = (out.len() - length_at - 8) as u32;
        out[length_at..length_at + 4].copy_from_slice(&payload_len.to_be_bytes());
        let crc = crc32(&out[length_at + 4..]);
        out.extend_from_slice(&crc.to_be_bytes());
        chunk(&mut out, *b"IEND", 0, |_| {});
        Ok(out)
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
        let mut out = self.start_png(output_bytes)?;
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
