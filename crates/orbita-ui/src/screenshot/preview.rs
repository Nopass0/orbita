//! A restricted in-memory image for opening a screenshot notification.

use alloc::vec::Vec;

use super::{CaptureError, RegionImage};

const MAX_WIDTH: usize = 512;
const MAX_HEIGHT: usize = 288;

/// An opaque, tightly packed preview. Preview pixels use 0x00RRGGBB.
/// This value owns an independent thumbnail, not the desktop clipboard or a file.
#[derive(Debug)]
pub struct CapturePreview {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

impl CapturePreview {
    /// Fit `image` inside the caller's physical-pixel `viewport`, capped at 512×288.
    ///
    /// Smaller captures are not enlarged. Sampling is integer nearest-neighbour
    /// at each destination pixel's centre, preserving aspect up to the nearest
    /// smaller whole-pixel dimension and a minimum of 1 pixel on each axis.
    /// The output is at most 576 KiB. No clipboard, disk or decoder is accessed.
    ///
    /// # Errors
    /// An empty viewport is rejected, and an unsuccessful bounded reserve
    /// leaves `image` untouched.
    pub fn from_region(image: &RegionImage, viewport: (usize, usize)) -> Result<Self, CaptureError> {
        let max_w = viewport.0.min(MAX_WIDTH);
        let max_h = viewport.1.min(MAX_HEIGHT);
        if max_w == 0 || max_h == 0 {
            return Err(CaptureError::Empty);
        }
        // RegionImage's dimensions are nonzero and <= u16::MAX by construction.
        // Caps above make the aspect products safe on every supported target.
        let (sw, sh) = (image.width(), image.height());
        let (width, height) = fit(sw, sh, max_w, max_h);
        let count = width * height;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).map_err(|_| CaptureError::Allocation)?;
        let rgb = image.rgb();
        for y in 0..height {
            let source_y = centre(y, sh, height);
            for x in 0..width {
                let source_x = centre(x, sw, width);
                let i = (source_y * sw + source_x) * 3;
                pixels.push(u32::from(rgb[i]) << 16 | u32::from(rgb[i + 1]) << 8 | u32::from(rgb[i + 2]));
            }
        }
        Ok(Self { width, height, pixels })
    }

    /// Width and height in physical pixels, each nonzero.
    pub fn size(&self) -> (usize, usize) { (self.width, self.height) }

    /// Opaque XRGB pixels with exactly one tight row per preview scanline.
    pub fn pixels(&self) -> &[u32] { &self.pixels }
}

/// Preserve aspect while bounding both axes; a whole-pixel minimum keeps thin crops visible.
pub(super) fn fit(sw: usize, sh: usize, max_w: usize, max_h: usize) -> (usize, usize) {
    if sw <= max_w && sh <= max_h {
        (sw, sh)
    } else if max_w * sh <= max_h * sw {
        (max_w, (sh * max_w / sw).max(1))
    } else {
        ((sw * max_h / sh).max(1), max_h)
    }
}

/// Map a destination pixel centre to a valid source sample.
pub(super) fn centre(index: usize, source: usize, output: usize) -> usize {
    ((2 * index + 1) * source) / (2 * output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unscaled_preview_is_an_exact_independent_tight_copy() {
        let image = RegionImage { width: 2, height: 1, rgb: alloc::vec![1, 2, 3, 29, 16, 8] };
        let preview = CapturePreview::from_region(&image, (60, 60)).unwrap();
        assert_eq!(preview.size(), (2, 1));
        assert_eq!(preview.pixels(), &[0x0001_0203, 0x001d_1008]);
        assert_eq!(image.rgb(), &[1, 2, 3, 29, 16, 8]);
    }

    #[test]
    fn downsample_uses_centres_and_never_reads_an_edge_outside_the_crop() {
        let image = RegionImage {
            width: 4, height: 4,
            rgb: (0..16u8).flat_map(|i| [i, 2 * i, 4 * i]).collect(),
        };
        let result = CapturePreview::from_region(&image, (2, 7)).unwrap();
        assert_eq!(result.size(), (2, 2));
        assert_eq!(result.pixels(), &[0x0005_0a14, 0x0007_0e1c, 0x000d_1a34, 0x000f_1e3c]);
        assert!(matches!(CapturePreview::from_region(&image, (0, 7)), Err(CaptureError::Empty)));
    }

    #[test]
    fn bounds_hold_for_full_screen_and_single_row_or_column() {
        assert_eq!(fit(1920, 1080, MAX_WIDTH, MAX_HEIGHT), (512, 288));
        assert_eq!(fit(1080, 1920, MAX_WIDTH, MAX_HEIGHT), (162, 288));
        assert_eq!(fit(1, 65_535, MAX_WIDTH, MAX_HEIGHT), (1, 288));
        assert_eq!(fit(65_535, 1, MAX_WIDTH, MAX_HEIGHT), (512, 1));
        assert!(centre(511, 65_535, 512) < 65_535);
        assert!(centre(287, 65_535, 288) < 65_535);
        let image = RegionImage { width: 768, height: 432, rgb: alloc::vec![85; 768 * 432 * 3] };
        let preview = CapturePreview::from_region(&image, (usize::MAX, usize::MAX)).unwrap();
        assert_eq!(preview.size(), (512, 288));
        assert_eq!(preview.pixels().len() * size_of::<u32>(), 576 * 1024);
        assert!(preview.pixels().iter().all(|p| *p == 0x0055_5555));
    }
}
