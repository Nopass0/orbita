//! Bounded RGB8 pixel decoding for the SDK image proof, independent of shell.

use std::io::Cursor;

use png::{BitDepth, ColorType, Decoder, Limits};

use crate::png::read_ihdr;

pub(super) const MAX_INPUT: usize = 1024 * 1024;
const MAX_PIXELS: u64 = 1024 * 1024;
const DECODER_BUDGET: usize = 4 * 1024 * 1024;

/// Decode a static non-interlaced RGB8 PNG into tightly packed RGB triplets.
///
/// The accepted input length and the output pixel count are bounded separately.
/// Embedded text and color profiles are not decoded; no color conversion or
/// rendering is performed. The decoder's internal budget is best-effort.
pub(super) fn decode_rgb8(encoded: &[u8], max_pixels: u64) -> Result<Vec<u8>, &'static str> {
    if encoded.len() > MAX_INPUT {
        return Err("PNG input too large");
    }
    let header = read_ihdr(&mut &encoded[..], MAX_PIXELS.min(max_pixels))
        .map_err(|_| "invalid or oversized PNG header")?;
    if (header.depth, header.color, header.interlaced) != (8, 2, false) {
        return Err("unsupported PNG encoding");
    }

    let expected = (u64::from(header.width) * u64::from(header.height) * 3) as usize;
    let mut decoder = Decoder::new_with_limits(
        Cursor::new(encoded),
        Limits {
            bytes: DECODER_BUDGET,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|_| "invalid PNG data")?;
    if reader.info().animation_control.is_some() {
        return Err("animated PNG unsupported");
    }
    if reader.output_buffer_size() != Some(expected) {
        return Err("unexpected PNG output length");
    }

    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(expected)
        .map_err(|_| "PNG output allocation failed")?;
    pixels.resize(expected, 0);
    let info = reader
        .next_frame(&mut pixels)
        .map_err(|_| "invalid PNG frame")?;
    if (
        info.width,
        info.height,
        info.color_type,
        info.bit_depth,
        info.buffer_size(),
    ) != (
        header.width,
        header.height,
        ColorType::Rgb,
        BitDepth::Eight,
        expected,
    ) {
        return Err("unexpected PNG output layout");
    }
    reader.finish().map_err(|_| "incomplete PNG")?;
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_exact_pixels_at_the_budget() {
        assert_eq!(
            decode_rgb8(crate::SMALL_PNG, 6),
            Ok([0x43, 0x80, 0xff].repeat(6))
        );
        assert!(decode_rgb8(crate::SMALL_PNG, 5).is_err());
    }

    #[test]
    fn rejects_a_truncated_file_or_input_above_the_byte_limit() {
        assert!(decode_rgb8(&crate::SMALL_PNG[..47], 6).is_err());
        assert_eq!(
            decode_rgb8(&vec![0; MAX_INPUT + 1], 6),
            Err("PNG input too large")
        );
    }

    #[test]
    fn keeps_rgb_order_and_rejects_a_greyscale_png() {
        let make = |color, pixel: &[u8]| {
            let mut out = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut out, 2, 1);
                encoder.set_color(color);
                encoder.set_depth(BitDepth::Eight);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(pixel).unwrap();
                writer.finish().unwrap();
            }
            out
        };
        let row = [1, 9, 180, 55, 2, 90];
        assert_eq!(
            decode_rgb8(&make(ColorType::Rgb, &row), 2),
            Ok(row.to_vec())
        );
        assert_eq!(
            decode_rgb8(&make(ColorType::Grayscale, &[3, 7]), 2),
            Err("unsupported PNG encoding")
        );
    }
}
