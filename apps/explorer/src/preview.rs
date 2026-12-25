//! Image decoding stays in the Explorer process. Only a small, opaque
//! thumbnail can reach the desktop, regardless of the source dimensions.
#[path = "../../images/src/formats.rs"]
mod formats;
#[path = "../../images/src/scale.rs"]
mod scale;
use image::GenericImageView;
use orbita_sdk::view::workspace::files::{self, HEIGHT, WIDTH};
use std::io::{BufRead, BufReader, Seek};

pub(super) fn read(path: &str) -> Option<String> {
    if files::viewer(path) != "images" { return None; }
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > 4 * 1024 * 1024 { return None; }
    decode(BufReader::new(file), path)
}

fn decode(input: impl BufRead + Seek, path: &str) -> Option<String> {
    let image = formats::decode(input, path, (WIDTH * 2, HEIGHT * 2), formats::PREVIEW_BYTES)?;
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 { return None; }
    // Centre-crop without allocating a second full-resolution bitmap.
    let crop_w = (h * WIDTH / HEIGHT).clamp(1, w);
    let crop_h = (w * HEIGHT / WIDTH).clamp(1, h);
    let region = scale::Region { x:(w-crop_w)/2, y:(h-crop_h)/2, w:crop_w, h:crop_h };
    let mut scratch = Vec::new();
    files::thumbnail(scale::rgb(&image, region, (WIDTH,HEIGHT), &mut scratch)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn stock_svg_and_ico_have_real_thumbnail_pixels() {
        let svg = include_bytes!("../../../assets/icons/lucide/globe.svg");
        let ico = include_bytes!("../../../assets/icons/orbita.ico");
        for (path, bytes) in [("Globe.svg", svg.as_slice()), ("Orbita.ico", ico.as_slice())] {
            let msg = decode(Cursor::new(bytes), path).unwrap();
            let rgb = files::pixels(msg.strip_prefix("rgb\n").unwrap()).unwrap();
            assert_eq!(rgb.len(), 96 * 60 * 3);
            assert!(rgb.chunks_exact(3).any(|c| c != &rgb[..3]));
        }
    }

    #[test]
    fn minute_checkerboard_is_filtered_instead_of_aliasing_to_one_corner() {
        let mut ppm = b"P6\n192 120\n255\n".to_vec();
        for y in 0..120 {
            for x in 0..192 { ppm.extend_from_slice(&[((x+y)%2 * 255) as u8;3]); }
        }
        let msg = decode(Cursor::new(ppm), "check.ppm").unwrap();
        assert!(files::pixels(&msg[4..]).unwrap().iter().all(|&n| n == 128));
    }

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
