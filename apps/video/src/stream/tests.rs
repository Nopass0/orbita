use super::*;
const DEMO: &[u8] = include_bytes!("../../assets/orbit.avi");
use std::io::Cursor;

fn open(bytes: impl Into<Vec<u8>>) -> Result<Movie> {
    Movie::open(Cursor::new(bytes.into()))
}

#[test]
fn tiled_chroma_conversion_matches_scalar_pixels_and_rejects_short_planes() {
    let y:Vec<_> = (0..=255).collect();
    let v:Vec<_> = (0..64).map(|i| (i*47) as u8).collect();
    let u:Vec<_> = (0..64).map(|i| (i*61) as u8).collect();
    let mut rgb = vec![0; 256*3];
    let matrix = avc::Color::from_colr(None);
    avc::paint_420(16,&y,&u,&v,&mut rgb,matrix).unwrap();
    for (i,p) in rgb.chunks_exact(3).enumerate() {
        let chroma = i/32*8+(i%16)/2;
        assert_eq!(p,y4m::convert(y[i],u[chroma],v[chroma],false));
    }
    assert_eq!(avc::paint_420(16,&y,&u[..63],&v,&mut rgb,matrix), Err(Error::Invalid));
}

#[test]
fn packet_pages_handle_crossings_random_access_and_truncated_inputs() {
    let data: Vec<u8> = (0..3 * PAGE + 19).map(|i| (i % 251) as u8).collect();
    let reader: Reader = BufReader::new(Box::new(Cursor::new(data.clone())));
    let mut packets = Packets::new(reader, data.len() as u64, false);
    for (start, len) in [(PAGE - 13, 58), (0, 1), (PAGE, PAGE),
                         (3 * PAGE, 19), (7, data.len() - 7), (99, 1234)] {
        let mut got = vec![0;len];
        packets.read(Sample {start:start as u32, len:len as u32}, &mut got).unwrap();
        assert_eq!(&got, &data[start..start+len]);
    }
    assert_eq!(packets.read(Sample {start:data.len() as u32,len:1}, &mut [0]), Err(Error::Invalid));
    assert_eq!(packets.read(Sample {start:0,len:2}, &mut [0]), Err(Error::Invalid));
    let reader: Reader = BufReader::new(Box::new(Cursor::new(&b"short"[..])));
    let mut failed = Packets::new(reader, 10, false);
    for _ in 0..2 {
        assert_eq!(failed.read(Sample {start:0,len:9}, &mut [0;9]), Err(Error::Read));
    }
}

#[test]
fn interleaved_video_and_audio_reuse_buffered_file_ranges() {
    use std::{cell::Cell, rc::Rc};
    struct InputProbe {
        bytes: Cursor<&'static [u8]>,
        calls: Rc<Cell<usize>>,
    }
    impl Read for InputProbe {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            self.calls.set(self.calls.get()+1);
            self.bytes.read(bytes)
        }
    }
    impl Seek for InputProbe {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.calls.set(self.calls.get()+1);
            self.bytes.seek(pos)
        }
    }
    let calls = Rc::new(Cell::new(0));
    let mut movie=Movie::open(InputProbe {
        bytes:Cursor::new(crate::player::DEMO),
        calls:calls.clone(),
    }).unwrap();
    calls.set(0);
    let mut submissions = 0;
    for i in 0..30 {
        movie.decode(i).unwrap();
        movie.audio(movie.rate().time(i), 700, Default::default(), |_, _| {
            submissions += 1;
            true
        });
    }
    // Even a tick spanning two AAC packets submits the samples atomically.
    assert_eq!(submissions, 30);
    println!("30 MP4 frames plus AAC, file read/seek calls: {}",calls.get());
    assert!(calls.get()<10, "{} underlying file calls", calls.get());
}

#[test]
fn mp4_streams_real_baseline_frames_and_the_aac_track_in_lockstep() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/orbit.mp4");
    let mut movie = Movie::open(std::fs::File::open(path).unwrap()).unwrap();
    assert_eq!(movie.codec(), "H.264 + AAC");
    assert_eq!(movie.duration(), 8000);
    assert_eq!(movie.frame_at(3999), 119);
    assert_eq!(movie.frame_at(4000), 120);
    assert_eq!(movie.deadline(0), 34);
    let mut pcm = Vec::new();
    let mut mid = None;
    let mark = std::time::Instant::now();
    for i in 0..240 {
        movie.decode(i).unwrap();
        assert_eq!((movie.width, movie.height), (640, 360));
        if i == 120 { mid = Some(movie.pixels.clone()); }
        movie.audio(movie.rate().time(i), 1000, Default::default(), |chunk, hz| {
            assert_eq!(hz, 24000);
            assert!(!chunk.is_empty() && chunk.len() <= 4096);
            pcm.extend_from_slice(chunk);
            true
        });
    }
    println!("decode 240 H.264 + AAC frames at 640x360 in {:?}", mark.elapsed());
    assert_eq!(pcm.len(), 8 * 24000);
    assert!(pcm.iter().any(|x| x.unsigned_abs() > 2000));
    movie.decode(120).unwrap();
    assert_eq!(movie.pixels, mid.unwrap());
    movie.reset_audio();
    let mut half = Vec::new();
    movie.audio(4000, 500, Default::default(), |chunk, _| { half.extend_from_slice(chunk); true });
    assert!(half.len() >= 2400);
    let diff = pcm[96000..].iter().zip(&half).map(|(&x,&y)|
        (i32::from(x) - 2 * i32::from(y)).unsigned_abs() as u64).sum::<u64>();
    assert!(diff / (half.len() as u64) < 150);
}

#[test]
fn refused_audio_packets_are_retried_and_paused_seek_can_run_in_small_batches() {
    let mut movie = Movie::open(Cursor::new(crate::player::DEMO)).unwrap();
    let mut pending = Vec::new();
    movie.audio(325, 800, Default::default(), |chunk, _| { pending.extend_from_slice(chunk); false });
    assert_eq!(pending.len(), 2400);
    movie.audio(326, 800, Default::default(), |chunk, _| { assert_eq!(chunk, &pending); false });
    assert!(!movie.decode_step(14, 3).unwrap());
    assert!(movie.current.is_none());
    for _ in 0..4 { movie.decode_step(14, 3).unwrap(); }
    assert_eq!(movie.current, Some(14));
    assert!(movie.decode_step(75, 1).unwrap()); // random access point
}

#[test]
fn retry_preserves_the_decoded_tail_and_phase_of_a_multi_packet_batch() {
    for setting in ["0.5", "0.75", "1", "1.25", "1.5", "2"] {
        let speed = crate::player::Speed::parse(setting).unwrap();
        let mut movie = Movie::open(Cursor::new(crate::player::DEMO)).unwrap();
        let mut accepted = Vec::new();
        let mut expected = Vec::new();
        let mut reference = Movie::open(Cursor::new(crate::player::DEMO)).unwrap();
        for time in [333, 350, 372, 399, 413] {
            reference.audio(time, 800, speed, |samples, _| {
                expected.extend_from_slice(samples);
                true
            });
            let mut retry = Vec::new();
            movie.audio(time, 800, speed, |samples, _| {
                assert!(retry.is_empty());
                retry.extend_from_slice(samples);
                false
            });
            assert!(!retry.is_empty());
            movie.audio(time, 800, speed, |samples, _| {
                assert_eq!(retry, samples);
                accepted.extend_from_slice(samples);
                true
            });
            assert_eq!(accepted, expected);
        }
    }
}

#[test]
fn all_speeds_preserve_sample_time_across_the_complete_aac_track() {
    for (name, quarter) in [("0.5",2), ("0.75",3), ("1",4), ("1.25",5), ("1.5",6), ("2",8)] {
        let speed = crate::player::Speed::parse(name).unwrap();
        let mut movie = Movie::open(Cursor::new(crate::player::DEMO)).unwrap();
        let mut samples = 0;
        for wall in (0..32000 / quarter).step_by(41) {
            movie.audio(wall * quarter / 4, 700, speed, |pcm, hz| {
                assert_eq!(hz, 24_000);
                assert!(!pcm.is_empty() && pcm.len() <= 4096);
                samples += pcm.len();
                true
            });
        }
        assert!(movie.sound());
        assert_eq!(samples, 8 * 24_000 * 4 / quarter as usize);
    }
}

#[test]
fn scrubbing_handles_boundaries_and_reordered_presentation_timestamps() {
    for data in [DEMO, include_bytes!("../../assets/reordered.mp4").as_slice()] {
        let movie = open(data).unwrap();
        let last = movie.frame_at(movie.duration());
        assert_eq!(movie.frame_start(usize::MAX), movie.frame_start(last));
        for i in 0..=last {
            let start = movie.frame_start(i);
            assert_eq!(movie.frame_at(start), i);
            if i > 0 { assert_eq!(movie.deadline(i - 1), start); }
        }
    }
}

#[test]
fn hd_mp4_respects_the_bt709_matrix_and_stereo_audio_batch_limit() {
    let data = include_bytes!("../../assets/hd-bars.mp4");
    let mut movie = open(&data[..]).unwrap();
    assert_eq!(movie.duration(), 200);
    assert_eq!(movie.codec(), "H.264 + AAC");
    for i in [0, 4, 1] {
        assert!(movie.decode(i).unwrap());
        assert_eq!((movie.width, movie.height), (1280,720));
        for (band, expected) in [[255,0,0], [0,255,0], [0,0,255], [255,255,255]].iter().enumerate() {
            let at = (1280*360 + 160 + 320*band)*3;
            let rgb = &movie.pixels[at..at+3];
            assert!(rgb.iter().zip(expected).all(|(a,b)| a.abs_diff(*b) <= 4), "band {band}: {rgb:?}");
        }
    }
    for (label, samples) in [("0.5", 19200), ("1",9600), ("1.25",7680), ("2",4800)] {
        movie.reset_audio();
        let speed = crate::player::Speed::parse(label).unwrap();
        let mut audio = Vec::new();
        let mut refused = Vec::new();
        movie.audio(0, 1000, speed, |chunk, rate| {
            assert_eq!(rate, 48_000);
            assert!((3000..=4096).contains(&chunk.len()));
            refused.extend_from_slice(chunk);
            false
        });
        for time in (0..200).step_by(20) {
            movie.audio(time, 1000, speed, |chunk, rate| {
                assert_eq!(rate, 48_000);
                assert!((1..=4096).contains(&chunk.len()));
                audio.extend_from_slice(chunk);
                true
            });
        }
        assert!(!refused.is_empty());
        assert!(audio.starts_with(&refused));
        assert_eq!(audio.len(), samples);
        assert!(audio.iter().any(|v| v.unsigned_abs() > 500));
    }
}

#[test]
fn b_frames_are_presented_by_composition_time_instead_of_decode_order() {
    let data = include_bytes!("../../assets/reordered.mp4");
    let mut movie = open(&data[..]).unwrap();
    let Codec::Avc(video) = &movie.index.codec else { panic!() };
    assert!(video.order.iter().enumerate().any(|(i, &(_, d))| i != d));
    let mut frames = Vec::new();
    for i in 0..15 {
        assert!(movie.decode(i).unwrap());
        frames.push(movie.pixels.clone());
    }
    for i in [4, 2, 9, 7, 3, 14] {
        movie.decode(i).unwrap();
        assert_eq!(movie.pixels, frames[i]);
    }
}

#[test]
fn truncated_tables_and_bad_chunk_offsets_do_not_escape_the_file() {
    let data = crate::player::DEMO;
    for prefix in [8, 81, 4096, data.len() / 2] { assert!(open(&data[..prefix]).is_err()); }
    for (atom, offset) in [(b"stsz", 12), (b"stco", 12), (b"stsc", 16), (b"stts", 12)] {
        let mut modified = data.to_vec();
        let start = modified.windows(4).position(|w| w == atom).unwrap() + offset;
        modified[start..start + 4].fill(255);
        assert!(open(modified).is_err());
    }
}

#[test]
fn annex_b_start_codes_crossing_io_boundaries_are_indexed() {
    let bytes = crate::player::DEMO;
    let mut mp4 = Movie::open(Cursor::new(bytes)).unwrap();
    let start = bytes.windows(4).position(|w| w == b"avcC").unwrap() + 4;
    let mut extra = &bytes[start+6..];
    let mut elementary = Vec::new();
    for kind in [7, 8] {
        let n = u16::from_be_bytes([extra[0], extra[1]]) as usize;
        assert_eq!(extra[2] & 31, kind);
        elementary.extend([0, 0, 0, 1]);
        elementary.extend_from_slice(&extra[2..2+n]);
        extra = &extra[2+n+1..];
    }
    for sample in &mp4.index.frames[..9] {
        let mut data = &bytes[sample.start as usize..(sample.start + sample.len) as usize];
        while !data.is_empty() {
            let n = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
            elementary.extend([0, 0, 1]);
            elementary.extend_from_slice(&data[4..4+n]);
            data = &data[n+4..];
        }
    }
    assert!(elementary.len() > 16384);
    let mut raw = open(elementary).unwrap();
    assert_eq!(raw.index.frames.len(), 9);
    assert_eq!(raw.codec(), "H.264");
    for i in [0, 1, 7, 8, 0] {
        raw.decode(i).unwrap();
        mp4.decode(i).unwrap();
        assert!(raw.pixels == mp4.pixels, "mismatched picture {i}");
    }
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
        "YUV4MPEG2 W1281 H10\n",
        "YUV4MPEG2 W1 H1 Cmono F0:0\nFRAME\nx",
        "YUV4MPEG2 W1 H1 Cmono\nWRONG\nx",
    ] {
        assert!(open(bytes.as_bytes()).is_err(), "{bytes}");
    }
}

#[test]
fn picture_and_video_share_the_same_720p_surface_limit() {
    let mut bytes = b"YUV4MPEG2 W1280 H720 Cmono\nFRAME\n".to_vec();
    bytes.extend(std::iter::repeat_n(235, 1280*720));
    let mut movie = open(bytes).unwrap();
    movie.decode(0).unwrap();
    assert_eq!((movie.width,movie.height), (1280,720));
    assert_eq!(movie.pixels.len(), 1280 * 720 * 3);
    assert_eq!(allocate(&mut movie.pixels,1281,720),Err(Error::Limit));
    assert_eq!(allocate(&mut movie.pixels,1280,721),Err(Error::Limit));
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
