//! Bounded baseline JPEG decode for the native image probe.

use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use super::pixels::{ImagePixels, MAX_INPUT, MAX_PIXELS, PixelLayout};

const MAX_JPEG_EDGE: usize = 2048;

/// Decode a bounded 8-bit baseline grayscale, RGB or YCbCr JPEG to RGB.
///
/// Reject oversize input and dimensions before allocating a pixel buffer.
/// Strict decoder settings and no architecture-specific backend are used.
/// Unsupported variants, missing EOI, or a mismatching decoded size fail
/// without exposing a partial output buffer. No color management is applied.
pub(super) fn decode(encoded: &[u8], max_pixels: u64) -> Result<ImagePixels, &'static str> {
    if encoded.len() > MAX_INPUT {
        return Err("JPEG input too large");
    }
    if !encoded.starts_with(&[0xff, 0xd8]) || !encoded.ends_with(&[0xff, 0xd9]) {
        return Err("incomplete JPEG");
    }
    let options = DecoderOptions::new_safe()
        .set_max_width(MAX_JPEG_EDGE)
        .set_max_height(MAX_JPEG_EDGE)
        .set_strict_mode(true)
        .jpeg_set_max_scans(1)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut reader = JpegDecoder::new_with_options(ZCursor::new(encoded), options);
    reader.decode_headers().map_err(|_| "invalid JPEG header")?;
    let info = reader.info().ok_or("missing JPEG header")?;
    // The pinned decoder's SOF default is BaselineDct, not a progressive frame.
    if info.sof != Default::default() || !matches!(info.components, 1 | 3)
        || !matches!(reader.input_colorspace(), Some(ColorSpace::Luma | ColorSpace::RGB | ColorSpace::YCbCr))
    {
        return Err("unsupported JPEG encoding");
    }
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > max_pixels.min(MAX_PIXELS) {
        return Err("JPEG exceeds pixel budget");
    }
    let expected = count as usize * 3;
    if reader.output_colorspace() != Some(ColorSpace::RGB) || reader.output_buffer_size() != Some(expected) {
        return Err("unexpected JPEG output layout");
    }
    let mut samples = Vec::new();
    samples.try_reserve_exact(expected).map_err(|_| "JPEG output allocation failed")?;
    samples.resize(expected, 0);
    reader.decode_into(&mut samples).map_err(|_| "invalid JPEG pixels")?;
    Ok(ImagePixels { width, height, layout: PixelLayout::Rgb, samples })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_luma_to_rgb_and_limits() {
        let decoded = decode(crate::NEUTRAL_JPEG, 64).unwrap();
        assert_eq!((decoded.width, decoded.height, decoded.layout), (8, 8, PixelLayout::Rgb));
        assert_eq!(decoded.samples, [128; 192]);
        assert_eq!(decode(crate::NEUTRAL_JPEG, 63), Err("JPEG exceeds pixel budget"));
        assert_eq!(decode(&vec![0; MAX_INPUT + 1], 64), Err("JPEG input too large"));
        assert_eq!(decode(&crate::NEUTRAL_JPEG[..crate::NEUTRAL_JPEG.len()-2], 64), Err("incomplete JPEG"));
        assert_eq!(decode(crate::SMALL_PNG, 64), Err("incomplete JPEG"));
    }
}
