//! RGB24 resampling shared by Images and Explorer. Compute the coverage of
//! every source pixel in a destination cell using integer coordinates. No
//! intermediate full-sized RGBA or floating-point bitmap is allocated.
use image::{DynamicImage, GenericImageView};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

// The input width is measured in output-width units. Each output cell
// therefore always has the same total weight (the input width).
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
    first: u32,
    last: u32,
}

impl Span {
    fn new(i: u32, extent: u32, count: u32) -> Self {
        let start = i * extent;
        let end = start + extent;
        Self { start, end, first: start / count, last: end.div_ceil(count) }
    }

    fn weights(self, unit: u32) -> impl Iterator<Item = (u32, u64)> {
        (self.first..self.last).map(move |pos| {
            let left = self.start.max(pos * unit);
            let right = self.end.min((pos + 1) * unit);
            (pos, u64::from(right - left))
        })
    }
}

/// Sample a crop. An identity transform of packed RGB rows borrows the
/// original bytes. Other cases reuse the caller's presentation buffer.
pub(super) fn rgb<'a>(
    image: &'a DynamicImage,
    source: Region,
    (width, height): (u32, u32),
    scratch: &'a mut Vec<u8>,
) -> Option<&'a [u8]> {
    oriented(image, source, (width, height), scratch, 0)
}

/// Project directly into a rotated crop without allocating a second source
/// bitmap. The work area is always bounded by the destination dimensions.
pub(super) fn oriented<'a>(
    image: &'a DynamicImage,
    source: Region,
    (width, height): (u32, u32),
    scratch: &'a mut Vec<u8>,
    turns: u8,
) -> Option<&'a [u8]> {
    let (iw, ih) = image.dimensions();
    let (w, h) = if turns & 1 == 0 { (iw, ih) } else { (ih, iw) };
    let Region { x, y, w: sw, h: sh } = source;
    if w > 8192 || h > 8192 || sw == 0 || sh == 0
        || x.checked_add(sw)? > w || y.checked_add(sh)? > h
        || !(1..=1280).contains(&width) || !(1..=720).contains(&height)
    {
        return None;
    }
    let bytes = (3 * width * height) as usize;
    if turns == 0 && sw == w && width == w && height == sh && let Some(rgb) = image.as_rgb8() {
        let at = (y * w * 3) as usize;
        return rgb.as_raw().get(at..at + bytes);
    }
    scratch.clear();
    scratch.try_reserve_exact(bytes).ok()?;
    if turns == 0 && sw == width && sh == height && let Some(rgb) = image.as_rgb8() {
        for row in y..y + sh {
            let at = ((row * w + x) * 3) as usize;
            scratch.extend_from_slice(&rgb.as_raw()[at..at + (sw * 3) as usize]);
        }
        return Some(scratch);
    }
    let mut columns = Vec::new();
    columns.try_reserve_exact(width as usize).ok()?;
    columns.extend((0..width).map(|col| Span::new(col, sw, width)));
    let area = u64::from(sw) * u64::from(sh) * 255;
    for row in 0..height {
        let band = Span::new(row, sh, height);
        for &column in &columns {
            let mut totals = [0u64; 3];
            for (sy, wy) in band.weights(height) {
                for (sx, wx) in column.weights(width) {
                    let (u, v) = (x + sx, y + sy);
                    let (px, py) = match turns & 3 {
                        1 => (v, ih - 1 - u),
                        2 => (iw - 1 - u, ih - 1 - v),
                        3 => (iw - 1 - v, u),
                        _ => (u, v),
                    };
                    let [r, g, b, alpha] = image.get_pixel(px, py).0;
                    let weight = wx * wy * u64::from(alpha);
                    totals[0] += u64::from(r) * weight;
                    totals[1] += u64::from(g) * weight;
                    totals[2] += u64::from(b) * weight;
                }
            }
            scratch.extend_from_slice(&totals.map(|sum| ((sum + area / 2) / area) as u8));
        }
    }
    Some(scratch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn equal_weights_keep_checkerboards_and_transparent_edges_neutral() {
        let input = RgbImage::from_fn(16, 8, |x,y| Rgb([((x+y) % 2 * 255) as u8; 3]));
        let image = DynamicImage::ImageRgb8(input);
        let rect = Region { x:0, y:0, w:16, h:8 };
        let mut scratch = Vec::new();
        assert_eq!(rgb(&image, rect, (8,4), &mut scratch).unwrap(), [128; 8*4*3]);
        let original = rgb(&image, rect, (16,8), &mut scratch).unwrap();
        assert_eq!(original.as_ptr(), image.as_bytes().as_ptr());
        let src = image::RgbaImage::from_raw(2,1,vec![255,0,0,0, 0,0,255,255]).unwrap();
        let crop = Region { x:0, y:0, w:2, h:1 };
        assert_eq!(rgb(&src.into(), crop, (1,1), &mut scratch).unwrap(), [0,0,128]);
    }

    #[test]
    fn fractional_coverage_and_crop_are_exact_on_both_axes() {
        let input = RgbImage::from_fn(5,5, |x,y| {
            Rgb([if x == 1 {255} else {0}, if y == 3 {255} else {0}, 120])
        });
        let image = DynamicImage::ImageRgb8(input);
        let rect = Region {x:1,y:1,w:3,h:3};
        let mut scratch = Vec::new();
        assert_eq!(rgb(&image, rect, (2,2), &mut scratch).unwrap(),
                   [170,0,120, 0,0,120, 170,170,120, 0,170,120]);
        assert_eq!(&rgb(&image, rect, (3,3), &mut scratch).unwrap()[..3], &[255,0,120]);
        for (w,h) in [(0,1), (1,0), (1281,1), (1,721)] {
            assert!(rgb(&image, rect, (w,h), &mut scratch).is_none());
        }
        for x in [3,u32::MAX] {
            assert!(rgb(&image, Region {x,..rect}, (1,1), &mut scratch).is_none());
        }
    }
}
