//! Image decoding stays in the Explorer process. Only a small, opaque
//! thumbnail can reach the desktop, regardless of the source dimensions.
use image::{GenericImageView, ImageFormat, ImageReader};
use orbita_sdk::view::workspace::files::{self, HEIGHT, WIDTH};
use std::io::{BufRead, BufReader, Seek};

pub(super) fn read(path: &str) -> Option<String> {
    if files::viewer(path) != "images" { return None; }
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > 4 * 1024 * 1024 { return None; }
    decode(BufReader::new(file), path)
}

fn decode(input: impl BufRead + Seek, path: &str) -> Option<String> {
    let mut reader = ImageReader::new(input).with_guessed_format().ok()?;
    if reader.format().is_none() {
        reader.set_format(ImageFormat::from_path(path).ok()?);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1920);
    limits.max_image_height = Some(1080);
    limits.max_alloc = Some(9 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 { return None; }
    // Centre-crop without allocating a second full-resolution bitmap.
    let crop_w = (h * WIDTH / HEIGHT).clamp(1, w);
    let crop_h = (w * HEIGHT / WIDTH).clamp(1, h);
    let mut rgb = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
    for y in 0..HEIGHT {
        let py = (h - crop_h) / 2 + (2 * y + 1) * crop_h / (2 * HEIGHT);
        for x in 0..WIDTH {
            let px = (w - crop_w) / 2 + (2 * x + 1) * crop_w / (2 * WIDTH);
            let p = image.get_pixel(px, py).0;
            rgb.extend(p[..3].iter().map(|&c| ((u16::from(c) * u16::from(p[3]) + 127) / 255) as u8));
        }
    }
    files::thumbnail(&rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn worker_handles_arbitrary_aspect_ratio_and_corrupt_files() {
        let png = include_bytes!("../../../sdk/ui-template/assets/alpine.png");
        let msg = decode(Cursor::new(png), "alpine.png").unwrap();
        let rgb = files::pixels(msg.strip_prefix("rgb\n").unwrap()).unwrap();
        assert_eq!(rgb.len(), 96 * 60 * 3);
        assert_ne!(rgb[..3], rgb[rgb.len()-3..]);
        assert!(decode(Cursor::new(&png[..24]), "bad.png").is_none());
        let ppm = b"P6\n1 3\n255\n\xff\0\0\0\xff\0\0\0\xff";
        let msg = decode(Cursor::new(ppm), "tiny.ppm").unwrap();
        let card = files::pixels(&msg[4..]).unwrap();
        assert!(card.chunks_exact(3).all(|p| p == [0, 255, 0]));
    }
}
