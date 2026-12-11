mod pixels;
mod png;

use std::fs::{self, File};
use std::io::{self, Read};

pub(crate) const SMALL_PNG: &[u8; 73] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0x12, 0x16, 0xf1,
    0x4d, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x70, 0x6e, 0xf8, 0x0f,
    0x41, 0x0c, 0x70, 0x16, 0x00, 0x65, 0x24, 0x0a, 0x8d, 0x5d, 0x8f, 0xb9, 0x5c, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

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
    let rgb = pixels::decode_rgb8(&encoded, 6)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    assert_eq!(rgb, [0x43, 0x80, 0xff].repeat(6));
    println!("orbita image probe: RGB bytes matched (18 bytes)");
    println!("orbita image probe: 3x2 RGB8, bounded header and unchanged source");
    Ok(())
}
