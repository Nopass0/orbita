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

// Wayland often uses ARGB for an entirely opaque row. Read native
// words only when the complete row is aligned and coincides with BGRA.
// A cropped row can be unaligned, including inside the same image.
#[cfg(target_endian = "little")]
fn opaque_row(pixels: &mut Vec<u32>, bytes: &[u8]) -> bool {
    // SAFETY: every u32 bit pattern is valid. The slice is immutable,
    // initialized and lives no longer than bytes. The two tails are
    // checked before using the aligned middle as a complete row.
    let (left, row, right) = unsafe { bytes.align_to::<u32>() };
    if !left.is_empty()
        || !right.is_empty()
        || row.len() < 16
        || row[0] >> 24 != 255
        || row[row.len() - 1] >> 24 != 255
    {
        return false;
    }
    // A bit of alpha is set in the reduction iff it was set in every
    // pixel. This check is independent of the RGB channels and padding.
    if row.iter().fold(u32::MAX, |mask, &pixel| mask & pixel) >> 24 != 255 {
        return false;
    }
    pixels.extend_from_slice(row);
    true
}

// Blend four premultiplied BGRA samples at a time. Equal to over_backing
// even for invalid premultiplication (overbright channels must saturate).
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
fn blend_row(pixels: &mut Vec<u32>, bytes: &[u8]) {
    use core::arch::x86_64::*;

    let (blocks, tail) = bytes.as_chunks::<16>();
    let count = blocks.len() * 4;
    let dst = &mut pixels.spare_capacity_mut()[..count];
    // SAFETY: SSE2 only. Each block reads and writes 16 nonoverlapping
    // bytes. The checked destination slice covers exactly four spare
    // words per input block. All these words are initialized before
    // changing the length. Unaligned loads and stores are intentional.
    unsafe {
        let weights = _mm_setr_epi16(30, 26, 24, 255, 30, 26, 24, 255);
        let blend = |dim| {
            // For v = 255*q + r <= 65025, the high half of
            // (v + 128) * 257 is q + (r >= 128), i.e. round(v/255).
            let v = _mm_mullo_epi16(dim, weights);
            _mm_mulhi_epu16(_mm_add_epi16(v, _mm_set1_epi16(128)), _mm_set1_epi16(257))
        };
        for (src, out) in blocks.iter().zip(dst.as_chunks_mut::<4>().0) {
            let data = _mm_loadu_si128(src.as_ptr().cast());
            let dim = _mm_sub_epi32(_mm_set1_epi32(255), _mm_srli_epi32::<24>(data));
            let pair = _mm_or_si128(dim, _mm_slli_epi32::<16>(dim));
            let lo = blend(_mm_unpacklo_epi32(pair, pair));
            let hi = blend(_mm_unpackhi_epi32(pair, pair));
            let pixel = _mm_adds_epu8(data, _mm_packus_epi16(lo, hi));
            _mm_storeu_si128(out.as_mut_ptr().cast(), pixel);
        }
        pixels.set_len(pixels.len() + count);
    }
    pixels.extend(tail.chunks_exact(4).map(over_backing));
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
            let visible = &bytes[..row];
            #[cfg(target_endian = "little")]
            if has_alpha && opaque_row(&mut pixels, visible) {
                continue;
            }
            let source = visible.chunks_exact(4);
            if has_alpha {
                #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
                blend_row(&mut pixels, visible);
                #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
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
    fn opaque_rows_match_mixed_rows_and_misaligned_crops_without_reading_padding() {
        for w in [1usize, 3, 7, 16, 29, 64, 71, 720] {
            for offset in 0..4 {
                let stride = 4 * (w + 5);
                let mut bytes = vec![0x11; offset + 2 * stride + w * 4];
                let data = &mut bytes[offset..];
                let mut expected = Vec::new();
                for y in 0..3 {
                    for x in 0..w {
                        let at = y * stride + x * 4;
                        let a = if y == 1 && x == w - 1 { 254 } else { 255 };
                        let pixel = [x as u8, 177, y as u8, a];
                        data[at..at + 4].copy_from_slice(&pixel);
                        expected.push(over_backing(&pixel));
                    }
                }
                let frame =
                    BitmapWallpaper::from_window_bgra(w as u32, 3, stride, true, data).unwrap();
                assert_eq!(&frame.pixels[..], &expected);
                assert_eq!(frame.dimensions(), (w, 3));
            }
        }
    }

    #[test]
    fn mixed_alpha_matches_each_channel_across_lanes_padding_and_tails() {
        for width in [3, 4, 5, 6, 7, 16, 31, 32, 127, 932] {
            for offset in 0..16 {
                let stride = 4 * width + 12;
                let mut source = vec![0xcc; offset + stride * 3 + 4 * width];
                let data = &mut source[offset..];
                let mut expected = Vec::new();
                for (y, row) in data.chunks_mut(stride).enumerate() {
                    for (x, p) in row[..4 * width].chunks_exact_mut(4).enumerate() {
                        let a = (x * 53 + y * 71 + offset) as u8;
                        p.copy_from_slice(&[a ^ 0x7e, 255 - a, x as u8, a]);
                        expected.push(over_backing(p));
                    }
                }
                let frame =
                    BitmapWallpaper::from_window_bgra(width as u32, 4, stride, true, data).unwrap();
                assert_eq!(&frame.pixels[..], &expected);
                assert!(frame.opaque);
            }
        }
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn opaque_row_refuses_every_missing_alpha_bit_in_every_position() {
        let bytes = [0xffu8; 4 * 33];
        let offset = bytes.as_ptr().align_offset(core::mem::align_of::<u32>());
        let mut pixels = vec![0x55667788];
        assert!(opaque_row(&mut pixels, &bytes[offset..offset + 128]));
        assert_eq!(pixels.len(), 33);
        let mut source = [0xffu8; 4 * 33];
        let offset = source.as_ptr().align_offset(core::mem::align_of::<u32>());
        for x in 0..32 {
            for bit in 0..8 {
                let i = offset + 4 * x + 3;
                source[i] ^= 1 << bit;
                assert!(!opaque_row(&mut pixels, &source[offset..offset + 128]));
                assert_eq!(pixels.len(), 33);
                source[i] = 255;
            }
        }
        assert_eq!(pixels[0], 0x55667788);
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
