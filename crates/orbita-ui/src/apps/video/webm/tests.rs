use super::super::{Embedded, Player};
use super::*;

const VP8: &[u8] = include_bytes!("../fixtures/chart-vp8.webm");
const VP9: &[u8] = include_bytes!("../fixtures/chart-vp9.webm");

#[test]
fn decoded_webm_frames_match_ffmpeg_and_seek_both_directions() {
    use crate::gfx::bitmap::crc32;
    for (input, codec, checksums) in [
        (
            VP8,
            "VP8",
            [
                0xb7c64f7b, 0xc681a649, 0x4106d83f, 0x7b8c3453, 0x76a62b6e, 0x08522590, 0x0641a484,
                0x845c08ed, 0xb4a2ea64, 0xb341f91b, 0x61301631, 0x6c437e28,
            ],
        ),
        (
            VP9,
            "VP9",
            [
                0xb30e4131, 0x22adf2eb, 0x0f93b60d, 0xd5a4885e, 0x1fa9cae9, 0x27e7bbd2, 0x26d539d7,
                0x1d05a381, 0xac4e56b0, 0x2d87d105, 0xec56d423, 0xffb7f15d,
            ],
        ),
    ] {
        let movie = Movie::parse(Cow::Borrowed(input)).unwrap();
        assert_eq!(movie.codec(), codec);
        assert_eq!(movie.frames.len(), 12);
        assert!((1.99..2.01).contains(&movie.duration()));
        assert!(movie.jpeg(0).is_none());
        let cfg = movie.webm.as_ref().unwrap();
        assert_eq!(cfg.keys, [0, 6]);
        let mut cursor = Cursor::new(&movie, cfg, 0).unwrap();
        let mut rgb = [0u32; 12];
        let mut p = Player::new(movie.clone());
        for (i, expected) in checksums.into_iter().enumerate() {
            let decoded = cursor.packet(&movie, cfg).unwrap().unwrap();
            assert_eq!(crc32(&decoded.yuv()), expected, "{codec} frame {i}");
            p.seek(movie.time(i));
            p.decode().unwrap();
            let image = &p.picture.as_ref().unwrap().image;
            assert_eq!(image.dimensions(), (96, 64));
            rgb[i] = crc32(&image.encode_png().unwrap());
        }
        for i in [0, 5, 1, 6, 11, 4, 10, 2, 1, 0] {
            p.seek(movie.time(i));
            for _ in 0..6 {
                p.decode().unwrap();
                if !p.pipeline.waiting {
                    break;
                }
            }
            let frame = p.picture.as_ref().unwrap();
            assert_eq!(frame.index, i);
            assert_eq!(crc32(&frame.image.encode_png().unwrap()), rgb[i]);
        }
        let clip = Embedded::parse(input.to_vec()).unwrap();
        assert_eq!(clip.size(), (96, 64));
        assert!(clip.muted() && !clip.playing());
        assert!(super::super::poster(input.to_vec()).is_some());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn opus_decode_uses_delay_discard_padding_and_mixer_correctly() {
    use crate::system::NullSystem;
    let stamps = [14080, 30080, 57120, 73120, 78400, 87200, 90080];
    // FFmpeg -c:a libopus at 48 kHz using the authored channel count.
    // Allow one LSB for rounding versus saturating float conversion.
    for (input, expected) in [
        (VP8, [-2181i16, -3219, -715, 3707, -2660, 966, -522]),
        (VP9, [-1539i16, -2253, -498, 2582, -1882, 684, -368]),
    ] {
        let movie = Movie::parse(Cow::Borrowed(input)).unwrap();
        assert_eq!(movie.audio_description(), " + Opus");
        let Some(Sound::Opus(track)) = &movie.audio else {
            panic!()
        };
        assert_eq!(track.frames(), 96000);
        let mut p = Player::new(movie.clone());
        p.pipeline.sound = true;
        let ready = |p: &mut Player| {
            for _ in 0..24 {
                if !p.service(&mut NullSystem).unwrap() {
                    assert!(!p.pipeline.waiting);
                    assert!(p.movie.has_audio());
                    return;
                }
            }
            panic!("no completed Opus window");
        };
        let mut audio = movie.track(0., 1.).unwrap();
        let mut measured = [0i16; 7];
        assert_eq!(movie.duration(), 2.0);
        for i in 0..96_000 {
            if i % 2400 == 0 {
                p.position = i as f64 / 48000.;
                ready(&mut p);
            }
            let out = audio.next_sample().unwrap();
            if let Some(slot) = stamps.iter().position(|&v| v == i) {
                measured[slot] = out[0];
                if input == VP8 {
                    assert_eq!(out[0], out[1]);
                }
            }
        }
        assert_eq!(audio.next_sample(), None);
        assert!(
            measured
                .iter()
                .zip(expected)
                .all(|(&a, b)| a.abs_diff(b) <= 1),
            "{measured:?}"
        );
        for n in [5, 0, 4, 1, 3, 2] {
            let time = stamps[n] as f64 / 48_000.;
            p.seek(time);
            ready(&mut p);
            let mut track = movie.track(time, 1.).unwrap();
            let first = track.next_sample().unwrap();
            assert!(
                first[0].abs_diff(measured[n]) <= 1,
                "at {n}: {first:?} vs {measured:?}"
            );
        }
    }
}

#[test]
fn lace_lengths_and_signed_timestamps_never_escape_their_parent() {
    fn parse(payload: &[u8]) -> Result<Vec<usize>> {
        let raw = Element::root(payload);
        let block = raw.block(20, 1000000)?;
        let mut lengths = Vec::new();
        block.audio(|r| {
            assert!(r.start >= 4 && r.end <= payload.len());
            lengths.push(r.len());
            Ok(())
        })?;
        Ok(lengths)
    }
    assert_eq!(parse(&[0x82, 0, 0, 0, 4, 5]).unwrap(), [2]);
    assert_eq!(parse(&[0x82, 0, 0, 2, 1, 1, 4, 5, 6]).unwrap(), [1, 2]);
    assert_eq!(parse(&[0x82, 0, 0, 4, 1, 4, 5, 6, 7]).unwrap(), [2, 2]);
    assert_eq!(
        parse(&[0x82, 0, 0, 6, 2, 0x82, 0xbe, 4, 5, 6, 7]).unwrap(),
        [2, 1, 1]
    );
    for data in [
        &[0x82, 0, 0, 2, 1, 255][..],
        &[0x82, 0, 0, 4, 1, 0],
        &[0x82, 0, 0, 6, 1, 0x88, 1],
        &[0x82, 0, 0, 6, 3, 0x80, 1, 2],
        &[0x82, 255, 234, 0, 0],
        &[0, 0, 0, 0, 0],
    ] {
        assert!(parse(data).is_err());
    }
    let block = Element::root(&[0x82, 255, 254, 0, 1])
        .block(20, 1000000)
        .unwrap();
    assert_eq!(block.stamp, 18_000_000);
}

#[test]
fn corrupt_headers_encrypted_tracks_and_changed_geometry_are_rejected() {
    fn changed(bytes: &[u8], pattern: &[u8], replacement: &[u8]) -> Vec<u8> {
        let mut data = bytes.to_vec();
        let start = data
            .windows(pattern.len())
            .position(|p| p == pattern)
            .unwrap();
        data[start..start + pattern.len()].copy_from_slice(replacement);
        data
    }
    for input in [VP8, VP9] {
        for n in (0..input.len()).step_by(37) {
            assert!(Movie::parse(Cow::Borrowed(&input[..n])).is_err());
        }
        for (pattern, replacement) in [
            (b"webm" as &[u8], b"mkv!" as &[u8]),
            (&[0xb0, 0x81, 96], &[0xb0, 0x81, 0]),
            (&[0x56, 0xbb], &[0x6d, 0x80]),
        ] {
            let data = changed(input, pattern, replacement);
            assert!(Movie::parse(Cow::Owned(data)).is_err());
        }
        let packet = Movie::parse(Cow::Borrowed(input)).unwrap().frames[0].clone();
        if input == VP8 {
            assert!(
                fabric_vp8::Decoder::fixed(192, 108)
                    .unwrap()
                    .decode(&input[packet])
                    .is_err()
            );
        } else {
            assert!(
                fabric_vp9::Decoder::fixed(192, 108)
                    .unwrap()
                    .decode(&input[packet])
                    .is_err()
            );
        }
    }
    assert!(fabric_vp9::Decoder::fixed(4096, 2160).is_err());
    assert!(fabric_vp8::Decoder::fixed(1280, 1280).is_err());
}
