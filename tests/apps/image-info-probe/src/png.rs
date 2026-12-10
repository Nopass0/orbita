//! Fixed-length IHDR metadata reader. No pixel decode or image allocation.

use std::io::{self, Read};

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const IHDR_PREFIX_LEN: usize = 33;

/// Validated information from the first PNG chunk, not its image data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Header {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u8,
    pub(super) color: u8,
    pub(super) interlaced: bool,
}

/// Refuse invalid structure, I/O errors, or a pixel budget excess.
#[derive(Debug)]
pub(super) enum Error {
    Io(io::Error),
    Format,
    TooManyPixels,
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self { Self::Io(value) }
}

/// Consume exactly 33 bytes on success and apply a caller-supplied pixel cap.
/// Zero is invalid, and reaching a valid header does not prove any later chunk.
pub(super) fn read_ihdr(reader: &mut impl Read, max_pixels: u64) -> Result<Header, Error> {
    let mut bytes = [0; IHDR_PREFIX_LEN];
    reader.read_exact(&mut bytes)?;
    if &bytes[..8] != SIGNATURE
        || &bytes[8..16] != b"\0\0\0\x0dIHDR"
        || crc32(&bytes[12..29]).to_be_bytes() != bytes[29..33]
    {
        return Err(Error::Format);
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let (depth, color) = (bytes[24], bytes[25]);
    let color_depth = match color {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !(1..=0x7fff_ffff).contains(&width)
        || !(1..=0x7fff_ffff).contains(&height)
        || !color_depth || bytes[26] != 0 || bytes[27] != 0 || bytes[28] > 1
    {
        return Err(Error::Format);
    }
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(Error::TooManyPixels);
    }
    Ok(Header { width, height, depth, color, interlaced: bytes[28] == 1 })
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &value in data {
        crc ^= u32::from(value);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn recheck(bytes: &mut [u8]) {
        let checksum = crc32(&bytes[12..29]).to_be_bytes();
        bytes[29..33].copy_from_slice(&checksum);
    }

    #[test]
    fn reads_only_fixed_prefix_and_checks_exact_pixel_budget() {
        let mut reader = Cursor::new(crate::SMALL_PNG);
        let out = read_ihdr(&mut reader, 6).unwrap();
        assert_eq!(out, Header { width: 3, height: 2, depth: 8, color: 2, interlaced: false });
        assert_eq!(reader.position(), 33);
        assert!(matches!(read_ihdr(&mut crate::SMALL_PNG.as_slice(), 5), Err(Error::TooManyPixels)));
    }

    #[test]
    fn rejects_every_truncated_prefix() {
        for len in 0..33 {
            let Err(Error::Io(error)) = read_ihdr(&mut &crate::SMALL_PNG[..len], u64::MAX)
              else { panic!("accepted incomplete header {len}") };
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        }
    }

    #[test]
    fn refuses_invalid_shape_crc_or_metadata_even_with_a_valid_crc() {
        let mut png = crate::SMALL_PNG.to_vec();
        png[31] ^= 1;
        assert!(matches!(read_ihdr(&mut png.as_slice(), 6), Err(Error::Format)));
        for (offset, bad) in [(0, 1), (11, 12), (16, 0x80), (19, 0), (24, 4),
                              (25, 5), (26, 1), (27, 1), (28, 2)] {
            let mut png = crate::SMALL_PNG.to_vec();
            png[offset] = bad;
            recheck(&mut png);
            assert!(matches!(read_ihdr(&mut png.as_slice(), u64::MAX), Err(Error::Format)), "{offset}");
        }
    }
}
