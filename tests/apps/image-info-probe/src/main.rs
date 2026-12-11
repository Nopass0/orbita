mod image;
mod jpeg;
mod pixels;
mod preview;
mod png;

use std::fs::{self, File};
use std::io::{self, Read};

pub(crate) const NEUTRAL_JPEG: &[u8] = include_bytes!("../fixtures/neutral-8x8.jpg");

pub(crate) const SMALL_PNG: &[u8; 73] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0x12, 0x16, 0xf1,
    0x4d, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x70, 0x6e, 0xf8, 0x0f,
    0x41, 0x0c, 0x70, 0x16, 0x00, 0x65, 0x24, 0x0a, 0x8d, 0x5d, 0x8f, 0xb9, 0x5c, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub(crate) const RGBA_SAMPLES: [u8; 16] = [247, 9, 41, 0, 2, 66, 121, 128, 210, 192, 6, 255, 9, 4, 7, 17];
pub(crate) const SMALL_RGBA_PNG: &[u8; 83] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d, 0x24, 0x00, 0x00, 0x00, 0x1a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xce, 0xa9, 0xc9, 0xc0, 0xe4, 0x54, 0xd9, 0xc0, 0x70, 0xe9, 0x00, 0xdb, 0x7f, 0x4e, 0x16, 0x76, 0x41, 0x00, 0x32, 0x13, 0x05, 0x23, 0xd5, 0xa4, 0x8d, 0x46, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82];

fn main() -> io::Result<()> {
    let path = "/home/orbita-media-info-fixture.png";
    fs::write(path, SMALL_PNG)?;
    let mut input = File::open(path)?;
    let report = png::read_ihdr(&mut input, 6).map_err(|e| match e {
        png::Error::Io(error) => error,
        _ => io::Error::new(io::ErrorKind::InvalidData, "unexpected PNG header"),
    })?;
    assert_eq!(
        (
            report.width,
            report.height,
            report.depth,
            report.color,
            report.interlaced
        ),
        (3, 2, 8, 2, false)
    );
    assert!(matches!(
        png::read_ihdr(&mut File::open(path)?, 5),
        Err(png::Error::TooManyPixels)
    ));
    assert_eq!(fs::read(path)?, SMALL_PNG);
    let mut encoded = Vec::new();
    File::open(path)?
        .take((pixels::MAX_INPUT + 1) as u64)
        .read_to_end(&mut encoded)?;
    let rgb = image::decode(&encoded, 6)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    assert_eq!((rgb.width, rgb.height, rgb.layout), (3, 2, pixels::PixelLayout::Rgb));
    assert_eq!(rgb.samples, [0x43, 0x80, 0xff].repeat(6));
    let alpha_path = "/home/orbita-media-rgba-fixture.png";
    fs::write(alpha_path, SMALL_RGBA_PNG)?;
    encoded.clear();
    File::open(alpha_path)?.take((pixels::MAX_INPUT + 1) as u64).read_to_end(&mut encoded)?;
    let alpha = image::decode(&encoded, 4)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    assert_eq!((alpha.width, alpha.height, alpha.layout), (2, 2, pixels::PixelLayout::Rgba));
    assert_eq!(alpha.samples, RGBA_SAMPLES);
    assert_eq!(fs::read(alpha_path)?, SMALL_RGBA_PNG);
    println!("orbita image probe: straight RGBA bytes matched (16 bytes)");
    let thumbnail = preview::fit(&alpha, (1, 1), [64, 128, 192])
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    assert_eq!((thumbnail.width, thumbnail.height), (1, 1));
    assert_eq!(thumbnail.rgb, [60, 120, 180]);
    println!("orbita image probe: fitted preview matched opaque RGB bytes");
    let jpeg_path = "/home/orbita-media-neutral-fixture.bin";
    fs::write(jpeg_path, NEUTRAL_JPEG)?;
    encoded.clear();
    File::open(jpeg_path)?.take((pixels::MAX_INPUT + 1) as u64).read_to_end(&mut encoded)?;
    let jpeg = image::decode(&encoded, 64)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    assert_eq!((jpeg.width, jpeg.height, jpeg.layout), (8, 8, pixels::PixelLayout::Rgb));
    assert_eq!(jpeg.samples, [128; 192]);
    assert_eq!(fs::read(jpeg_path)?, NEUTRAL_JPEG);
    println!("orbita image probe: baseline JPEG matched exact RGB bytes (192 bytes)");
    assert_eq!(image::decode(b"unsupported", 64), Err("unsupported image signature"));
    assert_eq!(image::decode(b"\xff\xd8", 64), Err("incomplete JPEG"));
    println!("orbita image probe: format selected from bytes without a suffix");

    jpeg::verify_color_fixture()
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    println!("orbita image probe: JPEG 4:2:0 colors and progressive rejection passed");
    println!("orbita image probe: RGB bytes matched (18 bytes)");
    println!("orbita image probe: 3x2 RGB8, bounded header and unchanged source");
    Ok(())
}
