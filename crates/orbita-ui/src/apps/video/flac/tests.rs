use super::*;
use crate::gfx::bitmap::crc32;
use alloc::vec;

const MONO: &[u8] = include_bytes!("../fixtures/spiral.flac");
const STEREO: &[u8] = include_bytes!("../fixtures/chart.flac");

#[test]
fn every_lossless_packet_reproduces_ffmpeg_pcm16_before_resampling() {
    for (source, rate, channels, frames, expected) in [
        (MONO, 8_000, 1, 32_000, 0xb9d72833u32),
        (STEREO, 44_100, 2, 22_050, 0x91e4abf7u32),
    ] {
        let (info, index, samples) = index::read(source).unwrap();
        assert_eq!(
            (info.rate, info.channels, samples),
            (rate, channels, frames)
        );
        let mut output = Vec::new();
        for p in &index {
            assert_eq!(p.start * info.channels * 2, output.len());
            for sample in decode::decode(info, p, source).unwrap() {
                for value in &sample[..info.channels] {
                    output.extend(value.to_le_bytes());
                }
            }
        }
        assert_eq!(crc32(&output), expected);
        let movie = Movie::parse(Cow::Borrowed(source)).unwrap();
        let Some(Sound::Flac(track)) = &movie.audio else {
            panic!("not a FLAC recording")
        };
        assert!(track.ring.capacity() * info.block <= 524_288);
        let mut cursor = Reader::new(track.clone());
        for p in index.iter().rev() {
            let id = track.packet(p.start).0;
            track.advance(source, id);
            let sample = p.start * info.channels * 2;
            let n = i16::from_le_bytes(output[sample..sample + 2].try_into().unwrap());
            assert_eq!(cursor.pair(p.start)[0][0], n);
        }
        let count = (movie.duration() * 48_000.) as usize;
        let mut playback = movie.track(0., 1.).unwrap();
        assert_eq!(
            core::iter::from_fn(|| playback.next_sample()).count(),
            count
        );
    }
}

#[test]
fn broken_frames_and_metadata_do_not_expose_unchecked_samples() {
    for source in [MONO, STEREO] {
        let (info, packets, _) = index::read(source).unwrap();
        let first = packets.first().unwrap();
        for n in [
            0,
            1,
            4,
            13,
            first.body.start,
            first.body.end,
            first.body.end + 2,
            source.len() - 1,
        ] {
            assert!(index::read(&source[..n]).is_none());
        }
        for at in [
            0,
            7,
            10,
            first.body.start - 1,
            first.body.start,
            first.body.end,
            source.len() - 1,
        ] {
            let mut changed = source.to_vec();
            changed[at] ^= 128;
            assert!(index::read(&changed).is_none(), "changed offset {at}");
        }
        let mut truncated = first.clone();
        truncated.body.end = truncated.body.start + 1;
        assert!(decode::decode(info, &truncated, source).is_none());
        let mut malformed = source.to_vec();
        malformed[first.body.start] |= 128;
        assert!(decode::decode(info, first, &malformed).is_none());
        malformed[first.body.clone()].fill(0);
        malformed[first.body.start] = 1;
        assert!(decode::decode(info, first, &malformed).is_none());
    }
    let mut tag = vec![0u8; 42];
    tag[..4].copy_from_slice(b"fLaC");
    tag[4] = 128;
    tag[7] = 34;
    assert!(index::read(&tag).is_none());
}
