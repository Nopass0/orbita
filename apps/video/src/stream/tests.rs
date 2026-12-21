use super::*;
use crate::player::DEMO;
use std::io::Cursor;

fn open(bytes: impl Into<Vec<u8>>) -> Result<Movie> {
    Movie::open(Cursor::new(bytes.into()))
}

fn ordinal(needle: &[u8]) -> usize {
    DEMO.windows(needle.len()).position(|s| s == needle).unwrap()
}

#[test]
fn bundled_avi_contains_a_loop_of_real_seekable_mjpeg_frames() {
    let mut movie = Movie::open(Cursor::new(DEMO)).unwrap();
    assert_eq!(movie.codec(), "MJPEG");
    assert_eq!(movie.duration(), 8000);
    assert_eq!(movie.rate().fps(), 15.);
    assert_eq!(movie.frame_at(0), 0);
    assert_eq!(movie.frame_at(3999), 59);
    assert_eq!(movie.frame_at(4000), 60);
    assert_eq!(movie.frame_at(8000), 119);
    assert!(movie.decode(0).unwrap());
    assert_eq!((movie.width, movie.height), (320, 180));
    assert_eq!(movie.pixels.len(), 320 * 180 * 3);
    let first = movie.pixels.clone();
    let memory = movie.pixels.as_ptr();
    assert!(!movie.decode(0).unwrap());
    for index in [60, 119, 12, 31] {
        assert!(movie.decode(index).unwrap());
        assert_ne!(movie.pixels, first);
        assert_eq!(movie.pixels.as_ptr(), memory);
    }
    assert!(movie.decode(0).unwrap());
    assert_eq!(movie.pixels, first);
    assert_eq!(movie.decode(120), Err(Error::Invalid));
}

#[test]
fn decodes_all_120_frames_from_a_real_file() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/orbit.avi");
    let mut movie = Movie::open(std::fs::File::open(path).unwrap()).unwrap();
    assert_eq!(movie.index.frames.len(), 120);
    for i in 0..120 {
        assert!(movie.decode(i).unwrap());
        assert_eq!(movie.pixels.len(), 320 * 180 * 3);
    }
}

#[test]
fn independent_gray_jpeg_stream_expands_to_packed_rgb() {
    let mut data = Vec::new();
    for luminance in [8, 230] {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 95)
            .encode(&[luminance; 64], 8, 8, image::ExtendedColorType::L8)
            .unwrap();
    }
    let mut movie = open(data).unwrap();
    movie.decode(0).unwrap();
    assert!(movie.pixels.iter().all(|&p| p < 12));
    movie.decode(1).unwrap();
    assert!(movie.pixels.iter().all(|&p| p > 222));
    assert_eq!(movie.pixels.len(), 8 * 8 * 3);
}

#[test]
fn raw_jpeg_index_ignores_thumbnail_markers_inside_metadata() {
    let demo = Movie::open(Cursor::new(DEMO)).unwrap();
    let mut bytes = Vec::new();
    for frame in &demo.index.frames[..2] {
        let start = frame.start as usize;
        let end = start + frame.len as usize;
        bytes.extend(&DEMO[start..start + 2]);
        bytes.extend([0xff, 0xe2, 0, 6, 0xff, 0xd8, 0xff, 0xd9]);
        bytes.extend(&DEMO[start + 2..end]);
    }
    let mut movie = open(bytes).unwrap();
    assert_eq!(movie.duration(), 80);
    assert_eq!(movie.frame_at(40), 1);
    movie.decode(1).unwrap();
    assert_eq!((movie.width, movie.height), (320, 180));
    assert!(open([0xff, 0xd8, 0xff, 0xe0, 0, 1]).is_err());
}

#[test]
fn avi_rejects_unrecognized_codec_truncation_and_invalid_sizes() {
    let mut bytes = DEMO.to_vec();
    let handler = ordinal(b"vidsMJPG") + 4;
    bytes[handler..handler + 4].copy_from_slice(b"H264");
    assert!(matches!(open(bytes), Err(Error::Codec)));
    assert!(open(&DEMO[..64]).is_err());
    let mut bytes = DEMO.to_vec();
    let len = ordinal(b"movi00dc") + 8;
    bytes[len..len + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(open(bytes), Err(Error::Invalid)));
    assert!(matches!(open(b"not video"), Err(Error::Codec)));
}

#[test]
fn y4m_decodes_color_and_handles_frame_headers_when_seeking() {
    let mut bytes = b"YUV4MPEG2 W2 H2 F24000:1001 Ip C420jpeg\nFRAME\n".to_vec();
    bytes.extend([16, 235, 16, 235, 128, 128]);
    bytes.extend(b"FRAME Xnote=test\n");
    bytes.extend([81, 81, 81, 81, 90, 240]);
    let mut movie = open(bytes).unwrap();
    assert_eq!(movie.codec(), "Y4M");
    assert_eq!(movie.duration(), 84);
    movie.decode(1).unwrap();
    assert!(movie.pixels.chunks_exact(3).all(|p| p[0] > 250 && p[1] < 3 && p[2] < 3));
    movie.decode(0).unwrap();
    assert_eq!(&movie.pixels[..6], [0, 0, 0, 255, 255, 255]);
}

#[test]
fn y4m_handles_odd_sizes_monochrome_and_full_range() {
    for (space, chroma_samples) in [("420", 2), ("422", 2), ("444", 3), ("mono", 0)] {
        let mut bytes = format!("YUV4MPEG2 W3 H1 F1:1 C{space} XCOLORRANGE=FULL\nFRAME\n").into_bytes();
        bytes.extend([12, 39, 231]);
        bytes.extend(std::iter::repeat_n(128, 2 * chroma_samples));
        let mut movie = open(bytes).unwrap();
        assert_eq!(movie.duration(), 1000);
        movie.decode(0).unwrap();
        assert_eq!(movie.pixels, [12, 12, 12, 39, 39, 39, 231, 231, 231]);
    }
}

#[test]
fn y4m_rejects_short_frames_unknown_depth_and_oversize_headers() {
    for bytes in [
        "YUV4MPEG2 W2 H2 C420\nFRAME\nxyz",
        "YUV4MPEG2 W2 H2 C420p10\nFRAME\n",
        "YUV4MPEG2 W961 H10\n",
        "YUV4MPEG2 W1 H1 Cmono F0:0\nFRAME\nx",
        "YUV4MPEG2 W1 H1 Cmono\nWRONG\nx",
    ] {
        assert!(open(bytes.as_bytes()).is_err(), "{bytes}");
    }
}

#[test]
fn fractional_rate_uses_absolute_deadlines_without_drift() {
    let rate = Rate::new(30000, 1001).unwrap();
    for i in 1..32768 {
        let deadline = rate.time(i);
        assert_eq!(rate.index(deadline - 1), i - 1);
        assert_eq!(rate.index(deadline), i);
    }
    assert!(Rate::new(u32::MAX, 1).is_err());
}
