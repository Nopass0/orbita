//! Non-interlaced, indexed PNGs emitted by AAPT2 and other icon tools.
//! Unfilter the packed row first. Only the exact image width is decoded,
//! so padding bits cannot add pixels or access an extra palette entry.
use super::PngError;
use alloc::vec::Vec;

pub(super) struct Palette {
    bits: usize,
    entries: Vec<u32>,
    alpha: bool,
}

impl Palette {
    pub fn new(depth: u8, width: usize, height: usize) -> Result<Self, PngError> {
        if !matches!(depth, 1 | 2 | 4 | 8) {
            return Err(PngError::Unsupported);
        }
        if width > 256 || height > 256 {
            return Err(PngError::Limit);
        }
        Ok(Self {
            bits: usize::from(depth),
            entries: Vec::new(),
            alpha: false,
        })
    }

    pub fn colors(&mut self, rgb: &[u8]) -> Result<(), PngError> {
        if !self.entries.is_empty()
            || rgb.is_empty()
            || rgb.len() > (3 << self.bits)
            || !rgb.len().is_multiple_of(3)
        {
            return Err(PngError::Format);
        }
        self.entries.extend(
            rgb.chunks_exact(3)
                .map(|c| u32::from_be_bytes([255, c[0], c[1], c[2]])),
        );
        Ok(())
    }

    pub fn transparency(&mut self, a: &[u8]) -> Result<(), PngError> {
        if self.alpha || a.is_empty() || a.len() > self.entries.len() {
            return Err(PngError::Format);
        }
        self.alpha = true;
        for (entry, &alpha) in self.entries.iter_mut().zip(a) {
            let [_, r, g, b] = entry.to_be_bytes();
            let mul = |v| ((u16::from(v) * u16::from(alpha) + 127) / 255) as u8;
            *entry = u32::from_be_bytes([alpha, mul(r), mul(g), mul(b)]);
        }
        Ok(())
    }

    pub fn stride(&self, width: usize) -> usize {
        (width * self.bits).div_ceil(8)
    }

    pub fn unpack(&self, row: &[u8], width: usize, pixels: &mut Vec<u32>) -> Result<(), PngError> {
        let mask = (1usize << self.bits) - 1;
        for x in 0..width {
            let pos = x * self.bits;
            let byte = row.get(pos / 8).ok_or(PngError::Data)?;
            let shift = 8 - self.bits - pos % 8;
            let index = (usize::from(*byte) >> shift) & mask;
            pixels.push(*self.entries.get(index).ok_or(PngError::Data)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{BitmapWallpaper, SIGNATURE, crc32};
    use super::*;

    #[test]
    fn android_palette_png_round_trips_the_aapt2_optimized_icon_pixel_for_pixel() {
        let bytes = include_bytes!("../../../../orbita-apk/tests/counter/Counter-alias.apk");
        let original = include_bytes!("../../../../orbita-apk/tests/counter/alias.png");
        let package = orbita_apk::Package::inspect(bytes.to_vec()).unwrap();
        let source = BitmapWallpaper::icon(original).unwrap();
        let icon = BitmapWallpaper::icon(package.icon().unwrap()).unwrap();
        assert_eq!((icon.width, icon.height), (source.width, source.height));
        assert_eq!(icon.pixels, source.pixels);
    }

    fn chunk(bytes: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let offset = bytes.len();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(&crc32(&bytes[offset..]).to_be_bytes());
    }

    fn icon(
        depth: u8,
        width: u32,
        height: u32,
        palette: &[u8],
        alpha: &[u8],
        data: &[u8],
    ) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        let mut hdr = width.to_be_bytes().to_vec();
        hdr.extend_from_slice(&height.to_be_bytes());
        hdr.extend_from_slice(&[depth, 3, 0, 0, 0]);
        chunk(&mut bytes, b"IHDR", &hdr);
        chunk(&mut bytes, b"PLTE", palette);
        if !alpha.is_empty() {
            chunk(&mut bytes, b"tRNS", alpha);
        }
        let data = miniz_oxide::deflate::compress_to_vec_zlib(data, 4);
        chunk(&mut bytes, b"IDAT", &data);
        chunk(&mut bytes, b"IEND", &[]);
        bytes
    }

    #[test]
    fn android_palette_png_handles_packed_depths_alpha_and_row_filters() {
        for (depth, data) in [
            (1, &[0, 0b0101_1111][..]),
            (2, &[0, 0b0001_0011][..]),
            (4, &[0, 0x01, 0x0f][..]),
            (8, &[1, 0, 1, 255][..]),
        ] {
            let png = icon(depth, 3, 1, &[255, 0, 0, 0, 255, 170], &[0, 128], data);
            let tile = BitmapWallpaper::icon(&png).unwrap();
            assert_eq!(tile.pixels.as_slice(), [0, 0x80008055, 0]);
            assert!(BitmapWallpaper::decode_png(&png).is_err());
        }
        // Up depends on the previous packed row. Palette entries outside
        // the tRNS array remain opaque, as required for PNG.
        let png = icon(8, 2, 2, &[255, 0, 0, 1, 2, 3], &[0], &[0, 1, 0, 2, 255, 1]);
        assert_eq!(
            BitmapWallpaper::icon(&png).unwrap().pixels.as_slice(),
            [0xff010203, 0, 0, 0xff010203]
        );
    }

    #[test]
    fn android_palette_png_rejects_invalid_tables_dimensions_and_indices() {
        let colors = &[1, 2, 3, 4, 5, 6];
        for invalid in [
            icon(1, 1, 1, &[], &[], &[0, 0]),
            icon(1, 1, 1, &[0; 9], &[], &[0, 0]),
            icon(8, 1, 1, colors, &[0; 3], &[0, 0]),
            icon(8, 1, 1, colors, &[], &[0, 2]),
            icon(8, 257, 1, colors, &[], &[0; 258]),
            icon(3, 1, 1, colors, &[], &[0, 0]),
        ] {
            assert!(BitmapWallpaper::icon(&invalid).is_none());
        }
        let mut palette = Palette::new(4, 5, 1).unwrap();
        assert!(palette.transparency(&[0]).is_err());
        palette.colors(colors).unwrap();
        assert!(palette.colors(colors).is_err());
        palette.transparency(&[0]).unwrap();
        assert!(palette.transparency(&[0]).is_err());
    }
}
