//! Lossless test transport for pixels committed by a private Wayland client.
//! It is reachable only via the trusted boot fixture.
use crate::{
    runtime::wayland::{self, Frame},
    store::Store,
};
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::io::{self, Write};

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    png.extend_from_slice(&crc.sum().to_be_bytes());
}

fn encode(frame: &Frame) -> io::Result<Vec<u8>> {
    if !(1..=1280).contains(&frame.width)
        || !(1..=720).contains(&frame.height)
        || frame.rgb.len() != (frame.width * frame.height * 3) as usize
    {
        return Err(io::Error::other("invalid Wayland frame size"));
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [0; 13];
    header[..4].copy_from_slice(&frame.width.to_be_bytes());
    header[4..8].copy_from_slice(&frame.height.to_be_bytes());
    header[8] = 8;
    header[9] = 2;
    chunk(&mut png, b"IHDR", &header);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    let stride = frame.width as usize * 3;
    let mut row = vec![1; stride + 1];
    for pixels in frame.rgb.chunks_exact(stride) {
        // PNG's Sub filter is reversible and keeps solid widgets compact.
        row[1..4].copy_from_slice(&pixels[..3]);
        for i in 3..pixels.len() {
            row[i + 1] = pixels[i].wrapping_sub(pixels[i - 3]);
        }
        encoder.write_all(&row)?;
    }
    chunk(&mut png, b"IDAT", &encoder.finish()?);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

pub(crate) fn run(root: &mut Store, trace: bool) -> Result<(), String> {
    let image = wayland::capture_telegram(root, trace)?;
    let bytes = encode(&image).map_err(|e| e.to_string())?;
    println!(
        "elf: Wayland surface width={} height={} rgb_bytes={}",
        image.width,
        image.height,
        image.rgb.len()
    );
    super::emit_frame("telegram", "PNG", &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn packed_rows_are_exact_and_lengths_are_checked() {
        let mut frame = Frame {
            width: 2,
            owner: None,
            height: 2,
            rgb: vec![3, 7, 100, 1, 8, 90, 52, 103, 19, 52, 103, 19],
        };
        let encoded = encode(&frame).unwrap();
        assert_eq!(&encoded[37..41], b"IDAT");
        let mut result = Vec::new();
        flate2::read::ZlibDecoder::new(&encoded[41..])
            .read_to_end(&mut result)
            .unwrap();
        assert_eq!(result, [1, 3, 7, 100, 254, 1, 246, 1, 52, 103, 19, 0, 0, 0]);
        frame.rgb.pop();
        assert!(encode(&frame).is_err());
        frame.width = u32::MAX;
        assert!(encode(&frame).is_err());
    }
}
