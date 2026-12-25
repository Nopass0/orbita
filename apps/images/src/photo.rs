//! Decode and resize outside the compositor. A 4 MiB std heap cannot hold
//! an entire 1920×1080 RGB surface, so ordinary PNGs are read row by row.
use image::{
    DynamicImage, GenericImageView, ImageEncoder, ImageFormat, ImageReader, Rgb, RgbImage, Rgba, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
    imageops,
};
use std::io::{BufRead, BufReader, Seek};

const PREVIEW: (u32, u32) = (320, 208);
const MAX_SIDE: u32 = 8192;
const CACHE_SIDE: u32 = 640;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Transform {
    level: u8,
    turns: u8,
}

impl Transform {
    pub(super) fn zoom(self) -> u32 {
        1 << self.level
    }

    pub(super) fn changed(mut self, action: &str) -> Self {
        match action {
            "photo.more" => self.level = (self.level + 1).min(2),
            "photo.less" => self.level = self.level.saturating_sub(1),
            "photo.fit" => self.level = 0,
            "photo.toggle" => self.level = if self.level == 2 { 0 } else { 2 },
            "photo.rotate" => self.turns = (self.turns + 1) % 4,
            _ => {}
        }
        self
    }
}

pub(super) struct Photo {
    pub(super) width: u32,
    pub(super) height: u32,
    pixels: DynamicImage,
}

impl Photo {
    pub(super) fn open(path: &str) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let size = std::fs::metadata(path).ok()?.len();
        Self::decode(BufReader::new(file), path, size)
    }

    fn decode(input: impl BufRead + Seek, path: &str, size: u64) -> Option<Self> {
        if size > 8 * 1024 * 1024 {
            return None;
        }
        let mut reader = ImageReader::new(input).with_guessed_format().ok()?;
        if reader.format().is_none() {
            reader.set_format(ImageFormat::from_path(path).ok()?);
        }
        if reader.format() == Some(ImageFormat::Png) {
            return Self::png(reader.into_inner());
        }
        // Some other decoders buffer the whole compressed stream. Leave
        // space for that buffer, codec scratch memory and the output frame.
        if size > 1024 * 1024 {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(1536 * 1024);
        reader.limits(limits);
        let pixels = reader.decode().ok()?;
        let (width, height) = pixels.dimensions();
        (width > 0 && height > 0).then_some(Self { width, height, pixels })
    }

    fn png(input: impl BufRead + Seek) -> Option<Self> {
        let mut decoder = png::Decoder::new(input);
        decoder.set_limits(png::Limits { bytes: 512 * 1024 });
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let info = decoder.read_header_info().ok()?;
        let (width, height) = (info.width, info.height);
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return None;
        }
        let mut reader = decoder.read_info().ok()?;
        let (color, png::BitDepth::Eight) = reader.output_color_type() else { return None };
        let channels = color.samples();
        if reader.info().interlaced {
            // Adam7 passes do not provide full scanlines. Allow a bounded frame.
            let n = reader.output_buffer_size()?;
            if n > 1024 * 1024 {
                return None;
            }
            let mut data = vec![0; n];
            let info = reader.next_frame(&mut data).ok()?;
            if (info.width, info.height) != (width, height) {
                return None;
            }
            reader.finish().ok()?;
            let pixels = match channels {
                1 => DynamicImage::ImageLuma8(image::GrayImage::from_raw(width, height, data)?),
                2 => DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(width, height, data)?),
                3 => DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, data)?),
                4 => DynamicImage::ImageRgba8(RgbaImage::from_raw(width, height, data)?),
                _ => return None,
            };
            return Some(Self { width, height, pixels });
        }
        let longest = width.max(height).max(CACHE_SIDE);
        let w = ((width * CACHE_SIDE + longest / 2) / longest).max(1);
        let h = ((height * CACHE_SIDE + longest / 2) / longest).max(1);
        let mut cache = RgbaImage::new(w, h);
        // One row of alpha-weighted box averages. Bound the workspace even
        // for wide panoramas. RGB from hidden pixels must not tint edges.
        let mut sums = vec![[0u32; 5]; w as usize];
        for y in 0..height {
            let row = reader.next_row().ok()??;
            if row.data().len() != width as usize * channels {
                return None;
            }
            for (x, p) in row.data().chunks_exact(channels).enumerate() {
                let [r, g, b, a] = match *p {
                    [v] => [v, v, v, 255],
                    [v, a] => [v, v, v, a],
                    [r, g, b] => [r, g, b, 255],
                    [r, g, b, a] => [r, g, b, a],
                    _ => return None,
                };
                let sum = &mut sums[x * w as usize / width as usize];
                let alpha = u32::from(a);
                sum[0] += u32::from(r) * alpha;
                sum[1] += u32::from(g) * alpha;
                sum[2] += u32::from(b) * alpha;
                sum[3] += alpha;
                sum[4] += 1;
            }
            let dest_y = y * h / height;
            if (y + 1) * h / height != dest_y {
                for (x, sum) in sums.iter_mut().enumerate() {
                    let [r, g, b, a, n] = std::mem::take(sum);
                    let channel = |v| ((v + a / 2) / a.max(1)) as u8;
                    cache.put_pixel(
                        x as u32,
                        dest_y,
                        Rgba([channel(r), channel(g), channel(b), ((a + n / 2) / n) as u8]),
                    );
                }
            }
        }
        reader.finish().ok()?;
        Some(Self { width, height, pixels: DynamicImage::ImageRgba8(cache) })
    }

    fn render(&self, transform: Transform) -> RgbImage {
        let (max_w, max_h) = if transform.turns % 2 == 0 { PREVIEW } else { (PREVIEW.1, PREVIEW.0) };
        let (w, h) = self.pixels.dimensions();
        let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32) * transform.zoom() as f32;
        let axis = |len: u32, bound: u32| {
            let crop = ((bound as f32 / scale).round() as u32).clamp(1, len);
            let dst = ((len as f32 * scale).round() as u32).clamp(1, bound);
            ((len - crop) / 2, crop, dst)
        };
        let (x, cw, dw) = axis(w, max_w);
        let (y, ch, dh) = axis(h, max_h);
        let region = self.pixels.view(x, y, cw, ch);
        let scaled = imageops::thumbnail(&*region, dw, dh);
        let thumb = match transform.turns {
            1 => imageops::rotate90(&scaled),
            2 => imageops::rotate180(&scaled),
            3 => imageops::rotate270(&scaled),
            _ => scaled,
        };
        RgbImage::from_fn(thumb.width(), thumb.height(), |x, y| {
            let [r, g, b, a] = thumb[(x, y)].0;
            let base = if (x / 8 + y / 8).is_multiple_of(2) { 142u32 } else { 183u32 };
            let a = u32::from(a);
            Rgb([r, g, b].map(|c| ((u32::from(c) * a + base * (255 - a) + 127) / 255) as u8))
        })
    }

    pub(super) fn preview(&self, transform: Transform) -> Option<Vec<u8>> {
        let canvas = self.render(transform);
        let mut bytes = Vec::with_capacity(canvas.len() + 2048);
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Sub)
            .write_image(&canvas, canvas.width(), canvas.height(), image::ExtendedColorType::Rgb8)
            .ok()?;
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const ALPINE: &[u8] = include_bytes!("../../../assets/wallpapers/previews/alpine.png");

    fn decode(bytes: &[u8]) -> Option<Photo> {
        Photo::decode(Cursor::new(bytes), "test.png", bytes.len() as u64)
    }

    #[test]
    fn opaque_rgb_canvas_and_invalid_input() {
        let photo = decode(ALPINE).unwrap();
        assert_eq!((photo.width, photo.height), (96, 60));
        let bytes = photo.preview(Transform::default()).unwrap();
        assert_eq!(bytes[25], 2);
        assert!(bytes.len() <= 320 * 208 * 3 + 2048);
        assert!(decode(b"not png").is_none());
        for offset in [16, 42, ALPINE.len() / 2, ALPINE.len() - 4] {
            assert!(decode(&ALPINE[..offset]).is_none());
        }
        assert!(Photo::decode(Cursor::new(ALPINE), "x.png", 8 * 1024 * 1024 + 1).is_none());
    }

    #[test]
    fn large_png_row_decode_keeps_source_dimensions_and_limits_the_cache() {
        let photo = decode(include_bytes!("../../../assets/wallpapers/alpine.png")).unwrap();
        assert_eq!((photo.width, photo.height), (1280, 720));
        assert_eq!(photo.pixels.dimensions(), (640, 360));
        assert_eq!(photo.render(Transform::default()).dimensions(), (320, 180));
        assert_eq!(photo.render(Transform::default().changed("photo.rotate")).dimensions(), (117, 208));
    }

    #[test]
    fn zoom_uses_the_centre_crop_and_toggles_to_the_original_fit() {
        let pixels = RgbImage::from_fn(320, 208, |x, y| {
            if (120..200).contains(&x) && (78..130).contains(&y) {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let photo = Photo { width: 320, height: 208, pixels: pixels.into() };
        let fit = Transform::default();
        let zoom = fit.changed("photo.toggle");
        assert_eq!(zoom.zoom(), 4);
        assert_eq!(fit.changed("photo.more").zoom(), 2);
        assert_eq!(zoom.changed("photo.more"), zoom);
        assert_eq!(zoom.changed("photo.less").zoom(), 2);
        assert_eq!(zoom.changed("photo.fit"), fit);
        assert_eq!(fit.changed("photo.less"), fit);
        assert_eq!(fit.changed("unknown"), fit);
        assert_eq!(photo.render(fit)[(0, 0)], Rgb([0, 0, 255]));
        assert!(photo.render(zoom).pixels().all(|p| *p == Rgb([255, 0, 0])));
        assert_eq!(photo.render(zoom.changed("photo.toggle")), photo.render(fit));
    }

    #[test]
    fn rotate_preserves_content_and_never_writes_the_source() {
        let mut image = RgbImage::new(208, 320);
        image[(0, 0)] = Rgb([12, 34, 56]);
        let photo = Photo { width: 208, height: 320, pixels: image.into() };
        let right = Transform::default().changed("photo.rotate");
        assert_eq!(photo.render(right)[(319, 0)], Rgb([12, 34, 56]));
        assert_eq!(
            right.changed("photo.rotate").changed("photo.rotate").changed("photo.rotate"),
            Transform::default()
        );
        assert_eq!(photo.pixels.get_pixel(0, 0), Rgba([12, 34, 56, 255]));
    }

    #[test]
    fn transparency_renders_over_an_opaque_checkerboard_and_bmp_is_supported() {
        let mut file = Cursor::new(Vec::new());
        RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 0])).write_to(&mut file, ImageFormat::Png).unwrap();
        let canvas = decode(file.get_ref()).unwrap().render(Transform::default());
        assert_eq!(canvas[(0, 0)], Rgb([142; 3]));
        assert_eq!(canvas[(8, 0)], Rgb([183; 3]));
        let mut file = Cursor::new(Vec::new());
        RgbImage::new(8, 6).write_to(&mut file, ImageFormat::Bmp).unwrap();
        let photo = decode(file.get_ref()).unwrap();
        assert_eq!(photo.pixels.dimensions(), (8, 6));
    }
}
