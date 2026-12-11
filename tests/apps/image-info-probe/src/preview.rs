//! Host-testable preview geometry and opaque RGB output; no window I/O.

use crate::pixels::{ImagePixels, MAX_PIXELS, PixelLayout};

const MAX_EDGE: u32 = 256;

/// Opaque, row-major RGB preview without letterboxing or padding.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Preview {
    /// Visible output columns.
    pub width: u32,
    /// Visible output rows.
    pub height: u32,
    /// Exactly three bytes per output pixel (red, green, blue).
    pub rgb: Vec<u8>,
}

/// Fit decoded pixels in the given box, without upscaling, and blend into RGB.
///
/// Each box edge must be 1..=256. A source with zero dimensions, over
/// 1,048,576 pixels, or a sample count inconsistent with its layout is
/// rejected before allocation. Nearest-neighbor sampling uses pixel centers
/// and rounds the smaller output dimension down (to at least one pixel).
/// Blending is straight-alpha over the supplied opaque background in encoded
/// byte space; this does not do color-profile or linear-light conversion.
/// For example, a 2×1 image in an 8×8 box remains 2×1.
pub(super) fn fit(
    image: &ImagePixels,
    bounds: (u32, u32),
    background: [u8; 3],
) -> Result<Preview, &'static str> {
    let (limit_w, limit_h) = bounds;
    if !(1..=MAX_EDGE).contains(&limit_w) || !(1..=MAX_EDGE).contains(&limit_h) {
        return Err("invalid preview bounds");
    }
    let (sw, sh) = (u64::from(image.width), u64::from(image.height));
    let pixels = sw * sh; // both original dimensions are u32
    if !(1..=MAX_PIXELS).contains(&pixels) {
        return Err("invalid preview source size");
    }
    let channels: usize = if image.layout == PixelLayout::Rgb { 3 } else { 4 };
    if image.samples.len() != pixels as usize * channels {
        return Err("invalid preview sample count");
    }
    let (mw, mh) = (sw.min(u64::from(limit_w)), sh.min(u64::from(limit_h)));
    let (width, height) = if mw * sh <= mh * sw {
        (mw, (sh * mw / sw).max(1))
    } else {
        ((sw * mh / sh).max(1), mh)
    };
    let mut rgb = Vec::new();
    rgb.try_reserve_exact((width * height * 3) as usize)
        .map_err(|_| "preview allocation failed")?;
    for y in 0..height {
        let sy = (2 * y + 1) * sh / (2 * height);
        for x in 0..width {
            let sx = (2 * x + 1) * sw / (2 * width);
            let index = (sy * sw + sx) as usize * channels;
            let color = &image.samples[index..index + channels];
            match image.layout {
                PixelLayout::Rgb => rgb.extend_from_slice(color),
                PixelLayout::Rgba => {
                    let a = u16::from(color[3]);
                    rgb.extend(color[..3].iter().zip(background).map(|(&s, b)| {
                        ((u16::from(s) * a + u16::from(b) * (255 - a) + 127) / 255) as u8
                    }));
                }
            }
        }
    }
    Ok(Preview { width: width as u32, height: height as u32, rgb })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_rgb_at_native_size_and_samples_centers_when_shrinking() {
        let src = ImagePixels {
            width: 4, height: 1, layout: PixelLayout::Rgb,
            samples: vec![1, 2, 3, 14, 15, 16, 21, 22, 23, 34, 35, 36],
        };
        let native = fit(&src, (8, 2), [0; 3]).unwrap();
        assert_eq!((native.width, native.height), (4, 1));
        assert_eq!(native.rgb, src.samples);
        let small = fit(&src, (2, 2), [0; 3]).unwrap();
        assert_eq!(small, Preview { width: 2, height: 1, rgb: vec![14, 15, 16, 34, 35, 36] });
    }

    #[test]
    fn composites_transparency_and_rejects_inconsistent_input() {
        let mut src = crate::pixels::decode(crate::SMALL_RGBA_PNG, 4).unwrap();
        let result = fit(&src, (2, 2), [64, 128, 192]).unwrap();
        assert_eq!(result.rgb, [64, 128, 192, 33, 97, 156, 210, 192, 6, 60, 120, 180]);
        assert_eq!(fit(&src, (1, 1), [64, 128, 192]).unwrap().rgb, [60, 120, 180]);
        assert!(fit(&src, (257, 1), [0; 3]).is_err());
        assert!(fit(&src, (1, 0), [0; 3]).is_err());
        src.samples.pop();
        assert!(fit(&src, (2, 2), [0; 3]).is_err());
        src.width = u32::MAX;
        src.height = u32::MAX;
        assert!(fit(&src, (2, 2), [0; 3]).is_err());
    }
}
