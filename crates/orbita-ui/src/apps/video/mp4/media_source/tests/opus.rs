//! Wrap the existing stereo chart packets in fragmented ISO BMFF. No
//! externally generated file, audio synthesis or decoder mock is needed.
use super::{AUDIO, FILMS, more, ready};
use crate::apps::video::{
    Movie,
    mp4::{
        media_source::{Append, Fault, MediaSource},
        next, required, u32_at,
    },
    opus::{Producer, Reader},
    pcm::Sound,
};
use alloc::{vec, vec::Vec};

const OGG: &[u8] = include_bytes!("../../../fixtures/chart.opus");

fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(8 + bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(bytes);
    out
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|i| i.to_be_bytes()).collect()
}

fn rewrite(mut input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let field = next(&mut input).unwrap();
        let mut payload = field.body.to_vec();
        match &field.kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => payload = rewrite(field.body),
            b"mdhd" => payload[12..16].copy_from_slice(&48_000u32.to_be_bytes()),
            // The AudioSampleEntry has its own pre-skip. This test stream
            // needs no additional edit list.
            b"edts" => continue,
            b"stsd" => {
                let mut remaining = &field.body[8..];
                let item = next(&mut remaining).unwrap();
                assert_eq!(item.kind, *b"mp4a");
                assert!(remaining.is_empty());
                let mut sample = item.body[..28].to_vec();
                sample[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
                assert_eq!(&OGG[28..39], b"OpusHead\x01\x02\x38");
                let mut d = vec![0, OGG[37]];
                for range in [38..40, 40..44, 44..46] {
                    d.extend(OGG[range].iter().rev());
                }
                d.push(OGG[46]);
                sample.extend(atom(b"dOps", &d));
                payload.truncate(8);
                payload.extend(atom(b"Opus", &sample));
            }
            _ => {}
        }
        out.extend(atom(&field.kind, &payload));
    }
    out
}

fn packets() -> Vec<&'static [u8]> {
    let mut rest = OGG;
    let mut units = Vec::new();
    while !rest.is_empty() {
        assert_eq!(&rest[..4], b"OggS");
        let (laces, mut data) = rest[27..].split_at(usize::from(rest[26]));
        for &size in laces {
            // These specific fixture packets all fit within a single lace.
            assert!(size < 255);
            let (packet, next) = data.split_at(usize::from(size));
            units.push(packet);
            data = next;
        }
        rest = data;
    }
    assert_eq!(units.len(), 103);
    units.split_off(2)
}

fn fragment(number: u32, start: u32, packets: &[&[u8]]) -> Vec<u8> {
    let content = |offset| {
        let mut trun = words(&[0x201, packets.len() as u32, offset]);
        for p in packets {
            trun.extend_from_slice(&(p.len() as u32).to_be_bytes());
        }
        let mut traf = atom(b"tfhd", &words(&[0x20008, 1, 960]));
        traf.extend(atom(b"tfdt", &words(&[0, start])));
        traf.extend(atom(b"trun", &trun));
        let mut moof = atom(b"mfhd", &words(&[0, number]));
        moof.extend(atom(b"traf", &traf));
        atom(b"moof", &moof)
    };
    let mut data = content(content(0).len() as u32 + 8);
    data.extend(atom(b"mdat", &packets.concat()));
    data
}

fn sample(movie: &Movie, start: usize, at: usize) -> i16 {
    let Some(Sound::Opus(track)) = movie.audio.as_ref() else {
        panic!("missing indexed Opus packets")
    };
    let mut cursor = None;
    for _ in 0..24 {
        let Some(first) = track.request(start as f64 / 48_000.).0 else {
            break;
        };
        Producer::advance(&mut cursor, track, &movie.data, first);
    }
    assert!(track.playable());
    Reader::new(track.clone()).pair(start + at)[0][0]
}

fn field(bytes: &[u8], name: &[u8; 4]) -> usize {
    bytes.windows(4).position(|part| part == name).unwrap() + 4
}

#[test]
fn fmp4_opus_checks_real_pcm_and_keeps_preroll_after_eviction() {
    let init = rewrite(AUDIO);
    let units = packets();
    let first = fragment(1, 0, &units[..50]);
    let second = fragment(2, 48_000, &units[50..]);
    for film in FILMS {
        let mut s = MediaSource::new();
        s.separate_audio().unwrap();
        for block in init.chunks(19) {
            more(s.append(1, block));
        }
        more(s.append(1, &first));
        more(s.append(0, film.init));
        let prefix = ready(s.append(0, film.first));
        assert_eq!(
            prefix.0.audio.as_ref().unwrap().format(),
            (48_000, 2, 47_688)
        );
        assert_eq!(prefix.0.frames.len(), 6);
        assert_eq!(prefix.0.codec(), film.codec);
        // FFmpeg -c:a libopus, 48 kHz stereo. Allow one LSB of rounding.
        assert!(sample(&prefix.0, 0, 14080).abs_diff(-1539) <= 1);
        assert!(sample(&prefix.0, 0, 30080).abs_diff(-2253) <= 1);
        more(s.append(0, film.last));
        let all = ready(s.append(1, &second));
        assert_eq!(all.0.frames.len(), 12);
        assert_eq!(all.0.audio.as_ref().unwrap().format(), (48_000, 2, 96_648));
        let (at, tail) = s.remove_before(1.3).unwrap().unwrap();
        assert_eq!(at, 1.);
        assert_eq!(tail.0.frames.len(), 6);
        assert_eq!(tail.0.audio.as_ref().unwrap().format(), (48_000, 2, 48_648));
        let seeked = sample(&all.0, 48_000, 14080);
        assert_ne!(seeked, 0);
        assert!(sample(&tail.0, 0, 14080).abs_diff(seeked) <= 1);
        assert!(matches!(s.close(), Ok(Append::End)));
    }
}

#[test]
fn fmp4_opus_rejects_invalid_configuration_and_rolls_back_bad_packets() {
    let init = rewrite(AUDIO);
    let at = field(&init, b"dOps");
    let mut s = MediaSource::new();
    s.separate_audio().unwrap();
    for (idx, value) in [
        (at, 1),
        (at + 1, 3),
        (at + 1, 1),
        (at + 2, 255),
        (at + 10, 1),
        (field(&init, b"url ") + 3, 0),
        (field(&init, b"mdhd") + 15, 0),
        (field(&init, b"Opus") + 7, 2),
    ] {
        let mut bad = init.clone();
        bad[idx] = value;
        assert_eq!(s.append(1, &bad).err(), Some(Fault::Invalid));
        assert_eq!(s.len(), 0);
    }
    for (key, tag) in [(b"Opus", b"enca"), (b"dOps", b"sinf")] {
        let mut bad = init.clone();
        let idx = field(&bad, key);
        bad[idx - 4..idx].copy_from_slice(tag);
        assert_eq!(s.append(1, &bad).err(), Some(Fault::Invalid));
        assert_eq!(s.len(), 0);
    }
    more(s.append(0, FILMS[0].init));
    more(s.append(0, FILMS[0].first));
    more(s.append(1, &init));
    let preserved = s.len();
    let first = fragment(1, 0, &packets()[..50]);
    let data = field(&first, b"trun") + 8;
    assert!(u32_at(&first, data).unwrap() > 0);
    for (index, value) in [
        (field(&first, b"tfhd") + 8, 959), // Not the duration of the Opus packet.
        (field(&first, b"tfdt") + 4, 48000), // Missing initial audio.
        (data, 0),                         // Not a local mdat.
        (data + 4, 8193),                  // Larger than a permitted packet.
    ] {
        let mut bad = first.clone();
        bad[index..index + 4].copy_from_slice(&u32::to_be_bytes(value));
        assert!(s.append(1, &bad).is_err());
        assert_eq!(s.len(), preserved);
    }
    let prefix = ready(s.append(1, &first));
    assert!(sample(&prefix.0, 0, 14080).abs_diff(-1539) <= 1);
}

fn muxed_init(video: &[u8]) -> Vec<u8> {
    let picture = required(video, b"moov").unwrap();
    let recording = rewrite(AUDIO);
    let sound = required(&recording, b"moov").unwrap();
    let mut track = required(sound, b"trak").unwrap().to_vec();
    let id = field(&track, b"tkhd") + 12;
    track[id..id + 4].copy_from_slice(&2u32.to_be_bytes());
    let mut audio = required(required(sound, b"mvex").unwrap(), b"trex")
        .unwrap()
        .to_vec();
    audio[4..8].copy_from_slice(&2u32.to_be_bytes());
    let mut mvex = required(picture, b"mvex").unwrap().to_vec();
    mvex.extend(atom(b"trex", &audio));
    let mut moov = atom(b"mvhd", required(picture, b"mvhd").unwrap());
    moov.extend(atom(b"trak", required(picture, b"trak").unwrap()));
    moov.extend(atom(b"trak", &track));
    moov.extend(atom(b"mvex", &mvex));
    let mut init = atom(b"ftyp", required(video, b"ftyp").unwrap());
    init.extend(atom(b"moov", &moov));
    init
}

#[test]
fn fmp4_opus_combined_requires_valid_sound_and_preserves_joint_groups() {
    let film = &FILMS[0];
    let units = packets();
    let mut s = MediaSource::new();
    more(s.append(0, &muxed_init(film.init)));
    let size = s.len();
    let pair = |video: &[u8], seq: u32, start: u32, samples: &[&[u8]]| {
        let mut data = video.to_vec();
        let mfhd = field(&data, b"mfhd") + 4;
        data[mfhd..mfhd + 4].copy_from_slice(&seq.to_be_bytes());
        let mut audio = fragment(seq + 1, start, samples);
        let id = field(&audio, b"tfhd") + 4;
        audio[id..id + 4].copy_from_slice(&2u32.to_be_bytes());
        data.extend(audio);
        data
    };
    let first = pair(film.first, 1, 0, &units[..50]);
    let mut bad = first.clone();
    let duration = film.first.len() + field(&bad[film.first.len()..], b"tfhd") + 8;
    bad[duration..duration + 4].copy_from_slice(&959u32.to_be_bytes());
    assert_eq!(s.append(0, &bad).err(), Some(Fault::Invalid));
    assert_eq!(s.len(), size);
    let start = ready(s.append(0, &first));
    assert!(sample(&start.0, 0, 14080).abs_diff(-1539) <= 1);
    let last = ready(s.append(0, &pair(film.last, 3, 48000, &units[50..])));
    assert_eq!(last.0.frames.len(), 12);
    assert_eq!(last.0.audio.as_ref().unwrap().format(), (48000, 2, 96648));
    let size = s.len();
    assert!(s.remove_before(1.3).unwrap().is_none());
    assert_eq!(s.len(), size);
    assert!(matches!(s.close(), Ok(Append::End)));
}

// Keep the browser integration test on the same verified packet sequence
// without putting a second audio asset in the image.
impl crate::apps::video::MediaSource {
    pub(crate) fn opus_fixture() -> Vec<u8> {
        let units = packets();
        let mut data = rewrite(AUDIO);
        data.extend(fragment(1, 0, &units[..50]));
        data.extend(fragment(2, 48_000, &units[50..]));
        data
    }
}
