//! Convert a frozen native window once. The guest has already released
//! its buffer, so sampling always operates on owned kernel memory.
use super::BitmapWallpaper;
use alloc::{sync::Arc, vec::Vec};

#[inline]
fn over_backing(pixel: &[u8]) -> u32 {
    let [b, g, r, a]: [u8; 4] = pixel.try_into().unwrap();
    if a == 255 {
        return u32::from_le_bytes([b, g, r, a]);
    }
    // Premultiplied components. Invalid overbright channels saturate.
    let dim = 255 - u16::from(a);
    let channel = |v: u8, bg: u16| v.saturating_add(((bg * dim + 127) / 255) as u8);
    u32::from_le_bytes([channel(b, 30), channel(g, 26), channel(r, 24), 255])
}

impl BitmapWallpaper {
    /// Copy the visible rows of a frozen BGRA or BGRX window directly to
    /// the compositor. The slice begins at the crop origin and ends with
    /// the final pixel. Row padding is never treated as image content.
    pub fn from_window_bgra(
        width: u32,
        height: u32,
        stride: usize,
        has_alpha: bool,
        data: &[u8],
    ) -> Option<Self> {
        let count = orbita_abi::nr::window_frame_len(u64::from(width), u64::from(height))? / 3;
        let width = width as usize;
        let height = height as usize;
        let row = width * 4;
        if stride < row
            || !stride.is_multiple_of(4)
            || (height - 1).checked_mul(stride)?.checked_add(row)? != data.len()
            || data.len() > 8 << 20
        {
            return None;
        }
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        for bytes in data.chunks(stride) {
            let source = bytes[..row].chunks_exact(4);
            if has_alpha {
                pixels.extend(source.map(over_backing));
            } else {
                pixels.extend(
                    source.map(|p| u32::from_le_bytes(p.try_into().unwrap()) | 0xff00_0000),
                );
            }
        }
        Some(Self {
            width,
            height,
            pixels: Arc::new(pixels),
            opaque: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn padded_bgrx_ignores_padding_and_unused_alpha_and_borrows_nothing() {
        let mut source = vec![
            3, 2, 1, 7, 6, 5, 4, 0, 100, 101, 102, 103, 9, 8, 7, 4, 12, 11, 10, 5,
        ];
        let image = BitmapWallpaper::from_window_bgra(2, 2, 12, false, &source).unwrap();
        source.fill(55);
        assert!(image.opaque);
        assert_eq!(
            &image.pixels[..],
            &[0xff010203, 0xff040506, 0xff070809, 0xff0a0b0c]
        );
    }

    #[test]
    fn premultiplied_pixels_match_the_rgb24_path_for_every_alpha_and_channel_value() {
        let mut source = Vec::new();
        let mut rgb = Vec::new();
        for a in 0..=255u8 {
            for v in 0..=255u8 {
                let [r, g, b] = [v, 255 - v, v.wrapping_mul(3)];
                source.extend_from_slice(&[b, g, r, a]);
                for (value, bg) in [(r, 24u16), (g, 26), (b, 30)] {
                    let amount = (bg * (255 - u16::from(a)) + 127) / 255;
                    rgb.push((u16::from(value) + amount).min(255) as u8);
                }
            }
        }
        let old = BitmapWallpaper::from_window_rgb24(256, 256, &rgb).unwrap();
        let new = BitmapWallpaper::from_window_bgra(256, 256, 1024, true, &source).unwrap();
        assert_eq!(old.pixels, new.pixels);
    }

    #[test]
    fn reject_empty_short_overflowing_and_ambiguous_interleaved_rows() {
        for (w, h, s, n) in [
            (0, 0, 0, 0),
            (1, 1, 3, 4),
            (1, 2, 5, 9),
            (2, 2, 8, 15),
            (2, 2, 8, 17),
            (1, 2, usize::MAX - 3, 4),
            (1921, 1, 7684, 7684),
            (1, 1081, 4, 4324),
        ] {
            assert!(BitmapWallpaper::from_window_bgra(w, h, s, true, &vec![0; n]).is_none());
        }
    }
}
