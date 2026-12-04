//! Bounded RGB PNG decoder for static desktop wallpapers.
//!
//! Supports opaque 8-bit truecolor PNGs without interlacing. The compressed
//! bytes, inflated scanlines and pixel surface all have explicit bounds.

use alloc::{vec, vec::Vec};
use miniz_oxide::inflate::{core::{DecompressorOxide, decompress, inflate_flags}, TINFLStatus};

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_PNG_BYTES: usize = 8 * 1024 * 1024;
const MAX_WIDTH: usize = 1920;
const MAX_HEIGHT: usize = 1080;

/// Why a wallpaper could not be decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngError {
    /// PNG signature, chunk order, or framing is invalid.
    Format,
    /// Pixel format is not opaque, non-interlaced RGB8.
    Unsupported,
    /// File size or image dimensions exceed the wallpaper bound.
    Limit,
    /// A chunk checksum is invalid.
    Checksum,
    /// Invalid zlib data, scanline length, or row filter.
    Data,
}

/// Decoded opaque BGRA surface, bounded to 1920 × 1080 pixels.
#[derive(Debug)]
pub struct BitmapWallpaper {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    motion: bool,
}

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

impl BitmapWallpaper {
    /// Decodes `png` into an opaque BGRA bitmap or returns the reason it was
    /// rejected. No filesystem, dynamic format plugins, or unsafe code.
    ///
    /// Files up to 8 MiB, 1–1920 pixels wide, and 1–1080 high are accepted.
    /// Trailing bytes, corrupt chunks and extra inflated data are rejected.
    pub fn decode_png(png: &[u8]) -> Result<Self, PngError> {
        if png.len() > MAX_PNG_BYTES {
            return Err(PngError::Limit);
        }
        let mut chunks = png.strip_prefix(SIGNATURE).ok_or(PngError::Format)?;
        let mut dims = None;
        let mut compressed = Vec::new();
        let mut idat_seen = false;
        let mut idat_closed = false;
        let mut end = false;
        while let Some(header) = chunks.get(..8) {
            let len = be_u32(header) as usize;
            let kind = &header[4..];
            let next = len.checked_add(12).ok_or(PngError::Format)?;
            let chunk = chunks.get(..next).ok_or(PngError::Format)?;
            let body = &chunk[8..8 + len];
            let expected_crc = be_u32(&chunk[8 + len..]);
            if crc32(&chunk[4..8 + len]) != expected_crc {
                return Err(PngError::Checksum);
            }
            chunks = &chunks[next..];
            if dims.is_none() && kind != b"IHDR" {
                return Err(PngError::Format);
            }
            if idat_seen && kind != b"IDAT" {
                idat_closed = true;
            }
            match kind {
                b"IHDR" => {
                    if dims.is_some() || body.len() != 13 {
                        return Err(PngError::Format);
                    }
                    let width = be_u32(body) as usize;
                    let height = be_u32(&body[4..]) as usize;
                    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
                        return Err(PngError::Limit);
                    }
                    if body[8..] != [8, 2, 0, 0, 0] {
                        return Err(PngError::Unsupported);
                    }
                    dims = Some((width, height));
                }
                b"IDAT" => {
                    if idat_closed {
                        return Err(PngError::Format);
                    }
                    idat_seen = true;
                    compressed.extend_from_slice(body);
                }
                b"IEND" => {
                    if !body.is_empty() || !chunks.is_empty() || compressed.is_empty() {
                        return Err(PngError::Format);
                    }
                    end = true;
                    break;
                }
                b"PLTE" if !idat_seen && !body.is_empty() && body.len() <= 768 && body.len() % 3 == 0 => {}
                b"tRNS" | b"acTL" | b"fcTL" | b"fdAT" => return Err(PngError::Unsupported),
                _ if kind[0] & 32 != 0 && kind.iter().all(u8::is_ascii_alphabetic) => {}
                _ => return Err(PngError::Format),
            }
        }
        if !end {
            return Err(PngError::Format);
        }
        let (width, height) = dims.ok_or(PngError::Format)?;
        let stride = 1 + width * 3;
        let mut scanlines = vec![0; stride * height];
        let mut state = alloc::boxed::Box::<DecompressorOxide>::default();
        let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
            | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        let (status, read, written) = decompress(&mut state, &compressed, &mut scanlines, 0, flags);
        if status != TINFLStatus::Done || read != compressed.len() || written != scanlines.len() {
            return Err(PngError::Data);
        }
        drop(compressed);
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            let (prev, current) = scanlines.split_at_mut(y * stride);
            let filter = current[0];
            if filter > 4 {
                return Err(PngError::Data);
            }
            let row = &mut current[1..stride];
            for x in 0..row.len() {
                let left = if x >= 3 { row[x - 3] } else { 0 };
                let up = if y > 0 { prev[prev.len() - stride + 1 + x] } else { 0 };
                let corner = if x >= 3 && y > 0 { prev[prev.len() - stride + 1 + x - 3] } else { 0 };
                row[x] = row[x].wrapping_add(match filter {
                    0 => 0,
                    1 => left,
                    2 => up,
                    3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                    _ => paeth(left, up, corner),
                });
            }
            pixels.extend(row.chunks_exact(3).map(|rgb| {
                0xff00_0000 | (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
            }));
        }
        Ok(Self { width, height, pixels, motion: false })
    }

    /// Makes a motion frame from a validated, exact-sized indexed decode.
    /// `pixels` are opaque BGRA; live frames use quick nearest sampling.
    pub(crate) fn live_frame(width: usize, height: usize, pixels: Vec<u32>) -> Self {
        debug_assert_eq!(width.checked_mul(height), Some(pixels.len()));
        debug_assert!(width > 0 && height > 0);
        Self { width, height, pixels, motion: true }
    }

    /// Whether this is a frame from a motion wallpaper bundle.
    pub(crate) fn is_motion(&self) -> bool {
        self.motion
    }

    /// Dimensions of the decoded bitmap in source pixels.
    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Fills `target` (a packed BGRA buffer) by center-cropping the image
    /// to cover `width × height`. PNGs use bilinear sampling and live frames
    /// use nearest-neighbor. No second full-size scaled surface is retained.
    /// Empty targets are left unchanged.
    pub(crate) fn fill_cover(&self, target: &mut [u32], width: usize, height: usize) {
        if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|n| n > target.len()) {
            return;
        }
        let scale = (width as f32 / self.width as f32).max(height as f32 / self.height as f32);
        if self.motion {
            let nearest = |p, dest, src| {
                let (a, b, w) = sample_axis(p, dest, src, scale);
                if w < 128 { a } else { b }
            };
            let xs: Vec<_> = (0..width).map(|x| nearest(x, width, self.width)).collect();
            let mut previous = None;
            for y in 0..height {
                let src_y = nearest(y, height, self.height);
                let at = y * width;
                if previous == Some(src_y) {
                    target.copy_within(at - width..at, at);
                } else {
                    let src = &self.pixels[src_y * self.width..][..self.width];
                    for (out, &x) in target[at..at + width].iter_mut().zip(&xs) {
                        *out = src[x];
                    }
                }
                previous = Some(src_y);
            }
            return;
        }
        let xs: Vec<_> = (0..width).map(|x| sample_axis(x, width, self.width, scale)).collect();
        for (y, row) in target[..width * height].chunks_exact_mut(width).enumerate() {
            let (top, bottom, wy) = sample_axis(y, height, self.height, scale);
            let a = &self.pixels[top * self.width..][..self.width];
            let b = &self.pixels[bottom * self.width..][..self.width];
            for (out, &(left, right, wx)) in row.iter_mut().zip(&xs) {
                *out = interpolate(interpolate(a[left], a[right], wx), interpolate(b[left], b[right], wx), wy);
            }
        }
    }
}

/// Converts a target pixel center to a clamped source pair plus fixed-point weight.
fn sample_axis(p: usize, dest: usize, src: usize, scale: f32) -> (usize, usize, u32) {
    let center = (p as f32 + 0.5 - dest as f32 * 0.5) / scale + src as f32 * 0.5 - 0.5;
    let c = center.clamp(0.0, (src - 1) as f32);
    let left = c as usize;
    (left, (left + 1).min(src - 1), ((c - left as f32) * 256.0) as u32)
}

/// Mixes three channels independently with an integer weight in 0..256.
fn interpolate(a: u32, b: u32, weight: u32) -> u32 {
    let chan = |shift: u32| -> u32 {
        ((((a >> shift) & 255) * (256 - weight) + ((b >> shift) & 255) * weight + 128) >> 8) << shift
    };
    0xff00_0000 | chan(0) | chan(8) | chan(16)
}

/// Selects the closest of the three preceding samples for PNG filter 4.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
    let p = a + b - c;
    let (da, db, dc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if da <= db && da <= dc { left } else if db <= dc { up } else { corner }
}

/// Builds the PNG CRC-32 table once at compile time.
const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = (c >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1));
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

/// Computes the CRC over a chunk type and payload.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    !bytes.iter().fold(u32::MAX, |acc, byte| (acc >> 8) ^ TABLE[((acc ^ u32::from(*byte)) & 255) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        png.extend_from_slice(&crc32(&png[start..]).to_be_bytes());
    }

    fn tiny(width: u32, height: u32, scanlines: &[u8]) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        let mut hdr = Vec::new();
        hdr.extend_from_slice(&width.to_be_bytes());
        hdr.extend_from_slice(&height.to_be_bytes());
        hdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &hdr);
        let data = miniz_oxide::deflate::compress_to_vec_zlib(scanlines, 4);
        let half = data.len() / 2;
        chunk(&mut out, b"IDAT", &data[..half]);
        chunk(&mut out, b"IDAT", &data[half..]);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn validates_filters_and_exact_rgb_pixels() {
        let bytes = tiny(2, 5, &[
            0, 1, 2, 3, 4, 5, 6,
            1, 7, 8, 9, 3, 3, 3,
            2, 1, 2, 3, 4, 5, 6,
            3, 1, 1, 1, 6, 7, 8,
            4, 1, 1, 1, 5, 5, 5,
        ]);
        let b = BitmapWallpaper::decode_png(&bytes).unwrap();
        assert_eq!(b.dimensions(), (2, 5));
        assert_eq!(b.pixels, [
            0xff010203, 0xff040506, 0xff070809, 0xff0a0b0c, 0xff080a0c,
            0xff0e1012, 0xff050607, 0xff0f1214, 0xff060708, 0xff141719,
        ]);
    }

    #[test]
    fn rejects_crc_trailing_truncation_bad_filter_and_inflate_overrun() {
        let valid = tiny(1, 1, &[0, 10, 20, 30]);
        let mut corrupt = valid.clone();
        corrupt[20] ^= 1;
        assert_eq!(BitmapWallpaper::decode_png(&corrupt).unwrap_err(), PngError::Checksum);
        assert_eq!(BitmapWallpaper::decode_png(&valid[..valid.len() - 1]).unwrap_err(), PngError::Format);
        let mut extra = valid;
        extra.push(0);
        assert_eq!(BitmapWallpaper::decode_png(&extra).unwrap_err(), PngError::Format);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1, 1, &[5, 0, 0, 0])).unwrap_err(), PngError::Data);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1, 1, &[0, 0, 0, 0, 0])).unwrap_err(), PngError::Data);
        assert_eq!(BitmapWallpaper::decode_png(&tiny(1921, 1, &[0; 4])).unwrap_err(), PngError::Limit);
    }

    #[test]
    fn center_crop_and_native_samples() {
        let b = BitmapWallpaper::decode_png(&tiny(4, 2, &[
            0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0,
            0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0,
        ])).unwrap();
        let mut dst = [0; 4];
        b.fill_cover(&mut dst, 2, 2);
        assert_eq!(dst, [0xff00ff00, 0xff0000ff, 0xff00ff00, 0xff0000ff]);
        let mut dst = [0; 8];
        b.fill_cover(&mut dst, 4, 2);
        assert_eq!(dst, b.pixels.as_slice());
    }
}
