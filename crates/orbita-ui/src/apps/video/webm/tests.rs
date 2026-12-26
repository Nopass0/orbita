use super::super::{Embedded, Player};
use super::*;

const VP8: &[u8] = include_bytes!("../fixtures/chart-vp8.webm");
const VP9: &[u8] = include_bytes!("../fixtures/chart-vp9.webm");
const AV1: &[u8] = include_bytes!("../fixtures/chart-av1.webm");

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
            AV1,
            "AV1",
            [
                0x88dd3e51, 0x28d6cf59, 0xd849f0ef, 0x917bff24, 0xdb293475, 0x11b29323, 0xe4e5d66b,
                0x5c27c2cb, 0x3aaf056d, 0x02a0d1e4, 0xe862c4f5, 0x37e7820d,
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
        (AV1, [-1539i16, -2253, -498, 2582, -1882, 684, -368]),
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
    for input in [VP8, VP9, AV1] {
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
        } else if input == AV1 {
            assert!(
                fabric_av1::fixed::Fixed::new(192, 108, &[])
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

#[test]
fn av1_track_and_packets_are_validated_before_allocation() {
    use fabric_av1::fixed::{Fixed, Limits};
    let movie = Movie::parse(Cow::Borrowed(AV1)).unwrap();
    let cfg = movie.webm.as_ref().unwrap();
    let init = &cfg.setup;
    assert_eq!(init.len(), 16);
    let start = AV1.windows(init.len()).position(|b| b == init).unwrap();
    for (index, bits) in [(0, 1), (1, 32), (2, 64), (2, 8), (3, 0x80), (5, 64)] {
        let mut bytes = AV1.to_vec();
        bytes[start + index] ^= bits;
        assert!(Movie::parse(Cow::Owned(bytes)).is_err(), "av1C {index}");
    }
    let limits = Limits::new(96, 64, init).unwrap();
    let key = &AV1[cfg.packets[0].clone()];
    let delta = &AV1[cfg.packets[1].clone()];
    let repeat = &AV1[cfg.packets[2].clone()];
    assert_eq!(limits.inspect(key), Ok((true, true)));
    assert_eq!(limits.inspect(delta), Ok((false, true)));
    assert_eq!(limits.inspect(repeat), Ok((false, true)));
    for bytes in [key, delta, repeat] {
        // Truncated lengths, not just truncated container elements.
        assert!(limits.inspect(&bytes[..bytes.len() - 1]).is_err());
        assert!(limits.inspect(&[bytes, repeat].concat()).is_err());
    }
    assert!(limits.inspect(&alloc::vec![0;1024*1024+1]).is_err());
    let mut decoder = Fixed::new(96, 64, init).unwrap();
    assert!(decoder.decode(delta).is_err());
    assert!(decoder.decode(key).is_err());
    let mut decoder = Fixed::new(96, 64, init).unwrap();
    assert!(decoder.decode(key).unwrap().is_some());
    assert!(decoder.decode(&[0x32, 1, 0x10]).is_err());
    assert!(decoder.decode(delta).is_err());
    assert!(Limits::new(1280, 721, &[]).is_err());
    assert!(Limits::new(96, 64, &alloc::vec![1;4097]).is_err());
    assert!(Fixed::new(96, 65, init).is_err());
    let max = vpx::charge(cfg.codec, 1280, 720).unwrap();
    assert_eq!(max, 4 * 1024 * 1024 + 72 * 1280 * 768);
    assert!(vpx::charge(cfg.codec, 720, 1280).is_ok());
    assert!(vpx::charge(cfg.codec, 1280, 721).is_err());
    assert!(vpx::charge(cfg.codec, usize::MAX, usize::MAX).is_err());
}

const AV1_MP4: &[u8] = include_bytes!("../fixtures/chart-av1.mp4");
const VP9_MP4: &[u8] = include_bytes!("../fixtures/chart-vp9.mp4");

#[test]
fn mp4_packets_match_all_twelve_webm_reference_pictures_and_seek() {
    use crate::gfx::bitmap::crc32;
    for (remux, original, codec) in [(AV1_MP4, AV1, "AV1"), (VP9_MP4, VP9, "VP9")] {
        let movie = Movie::parse(Cow::Borrowed(remux)).unwrap();
        let webm = Movie::parse(Cow::Borrowed(original)).unwrap();
        assert_eq!(movie.codec(), codec);
        assert_eq!(movie.frames.len(), 12);
        assert!((1.998..2.001).contains(&movie.duration()));
        assert_eq!(movie.webm.as_ref().unwrap().keys, [0, 6]);
        assert!(movie.jpeg(0).is_none());
        let mut reference = Player::new(webm);
        let mut sums = [0; 12];
        for (i, sum) in sums.iter_mut().enumerate() {
            reference.seek(reference.movie.time(i));
            reference.decode().unwrap();
            *sum = crc32(
                &reference
                    .picture
                    .as_ref()
                    .unwrap()
                    .image
                    .encode_png()
                    .unwrap(),
            );
        }
        let mut player = Player::new(movie);
        for i in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 1, 8, 3, 0] {
            player.seek(player.movie.time(i));
            for _ in 0..6 {
                player.decode().unwrap();
                if !player.pipeline.waiting {
                    break;
                }
            }
            let pic = player.picture.as_ref().unwrap();
            assert_eq!(pic.index, i);
            assert_eq!(
                crc32(&pic.image.encode_png().unwrap()),
                sums[i],
                "{codec} frame {i}"
            );
        }
        let view = Embedded::parse(remux.to_vec()).unwrap();
        assert_eq!(view.size(), (96, 64));
        assert!(view.muted() && !view.playing());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn mp4_packet_decoders_route_original_aac_samples_to_the_mixer() {
    use crate::system::NullSystem;
    for bytes in [AV1_MP4, VP9_MP4] {
        let mut p = Player::new(Movie::parse(Cow::Borrowed(bytes)).unwrap());
        assert_eq!(p.movie.audio_description(), " + AAC");
        p.pipeline.sound = true;
        let mut stream = p.movie.track(0., 1.).unwrap();
        for i in 0..96_000 {
            if i % 2400 == 0 {
                p.position = i as f64 / 48000.;
                for _ in 0..24 {
                    if !p.service(&mut NullSystem).unwrap() {
                        break;
                    }
                }
                assert!(!p.pipeline.waiting);
            }
            let sample = stream.next_sample().unwrap();
            // Same unmodified AAC stream and 48 kHz grid as chart.mp4.
            if let Some((_, expected)) = [(14080, -1613i16), (57120, -495), (90080, -370)]
                .into_iter()
                .find(|(j, _)| *j == i)
            {
                assert!(
                    sample.into_iter().all(|v| v.abs_diff(expected) < 96),
                    "{i} {sample:?}"
                );
            }
        }
        assert_eq!(stream.next_sample(), None);
    }
}

#[test]
fn mp4_refuses_malformed_or_replaced_coded_descriptions_and_packets() {
    for (bytes, tag) in [(AV1_MP4, b"av1C"), (VP9_MP4, b"vpcC")] {
        let cfg = bytes.windows(4).position(|s| s == tag).unwrap();
        let first = Movie::parse(Cow::Borrowed(bytes)).unwrap().frames[0].clone();
        for (start, value) in [
            (cfg, &b"sinf"[..]),
            (cfg - 4, &[0, 0, 0, 6]),
            (cfg + 4, &[0xff]),
            (first.start, &[0xff]),
        ] {
            let mut damage = bytes.to_vec();
            damage[start..start + value.len()].copy_from_slice(value);
            assert!(Movie::parse(Cow::Owned(damage)).is_err(), "offset {start}");
        }
        assert!(Movie::parse(Cow::Borrowed(&bytes[..first.end - 1])).is_err());
    }
}

#[test]
fn webm_names_accept_only_trailing_zero_padding() {
    let header = |data: &[u8]| tracks::doc(Element::root(data));
    header(b"\x42\x82\x86webm\0\0").unwrap();
    assert!(header(b"\x42\x82\x86webm\0x").is_err());
    assert!(header(b"\x42\x82\x85webm ").is_err());
    let mut track = *b"\xae\x97\xd7\x81\x01\x83\x81\x01\x86\x87V_VP8\0\0\xe0\x86\xb0\x81\x60\xba\x81\x40";
    let read = |data: &[u8]| tracks::read(Element::root(data)).map(|t| t.video.unwrap().size);
    assert_eq!(read(&track).unwrap(), (96, 64));
    track[16] = b'x';
    assert!(read(&track).is_err());
}
