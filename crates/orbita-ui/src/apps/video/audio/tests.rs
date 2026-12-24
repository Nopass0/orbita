use super::super::{Embedded, Movie, Player};
use crate::system::NullSystem;
use alloc::borrow::Cow;

const WAV: &[u8] = include_bytes!("../fixtures/spiral.wav");
const OPUS: &[u8] = include_bytes!("../fixtures/chart.opus");
const WEBA: &[u8] = include_bytes!("../fixtures/chart.weba");
const M4A: &[u8] = include_bytes!("../fixtures/chart.m4a");
const FLAC: &[u8] = include_bytes!("../fixtures/chart.flac");
const MP3: &[u8] = include_bytes!("../fixtures/chart.mp3");
const AAC: &[u8] = include_bytes!("../fixtures/chart.aac");

fn prime(p: &mut Player, at: f64) {
    p.seek(at);
    p.pipeline.sound = true;
    for _ in 0..32 {
        if !p.service(&mut NullSystem).unwrap() {
            assert!(!p.pipeline.waiting);
            assert!(p.picture.is_none());
            assert!(p.movie.has_audio());
            return;
        }
    }
    panic!("audio job did not finish")
}

#[test]
fn standalone_containers_expose_their_sample_clock_without_fictitious_frames() {
    for (source, name, seconds, rate, channels) in [
        (WAV, "WAV", 0.128, 8000, 1),
        (OPUS, "Ogg", 96648. / 48000., 48000, 2),
        (WEBA, "WebM", 2., 48000, 2),
        (FLAC, "FLAC", 0.5, 44100, 2),
        (MP3, "MP3", 2., 44100, 2),
        (M4A, "M4A", 2., 44100, 2),
        (AAC, "ADTS", 88. * 1024. / 44100., 44100, 2),
    ] {
        let m = Movie::parse(Cow::Borrowed(source)).unwrap_or_else(|e| panic!("{name} {e:?}"));
        assert_eq!(m.codec(), name);
        let audio = m.audio_only.unwrap();
        assert_eq!((audio.rate, audio.channels), (rate, channels));
        assert!(
            (m.duration() - seconds).abs() < 1e-5,
            "{name} {}",
            m.duration()
        );
        assert!(m.frames.is_empty() && m.jpeg(0).is_none());
        let mut p = Player::new(m.clone());
        prime(&mut p, seconds * 0.7);
        let mut a = m.track(p.position, 1.).unwrap();
        let samples: alloc::vec::Vec<_> = (0..512).map(|_| a.next_sample().unwrap()).collect();
        assert!(samples.iter().any(|s| s[0].unsigned_abs() > 15), "{name}");
        prime(&mut p, 0.);
        prime(&mut p, seconds * 0.7);
        let mut b = m.track(p.position, 1.).unwrap();
        assert_eq!(
            samples,
            (0..512)
                .map(|_| b.next_sample().unwrap())
                .collect::<alloc::vec::Vec<_>>()
        );
        p.step(1);
        assert!(!p.playing && p.position == m.duration());
        p.step(-1);
        assert_eq!(p.position, 0.);
        let clip = Embedded::parse(source.to_vec()).unwrap();
        assert!(clip.audio_only() && clip.has_audio());
        assert!(clip.muted() && !clip.playing());
        assert_eq!(clip.size(), (336, 76));
    }
}

#[test]
fn malformed_pcm_opus_aac_and_partial_files_never_become_a_track() {
    for source in [WAV, OPUS, WEBA, M4A, AAC, MP3, FLAC] {
        for n in [0, 1, 8, 18, source.len() - 1] {
            assert!(Movie::parse(Cow::Borrowed(&source[..n])).is_err());
        }
    }
    for (source, at) in [(WAV, 34), (OPUS, 60), (OPUS, 2401), (AAC, 5)] {
        let mut bad = source.to_vec();
        bad[at] ^= 0x80;
        assert!(Movie::parse(Cow::Owned(bad)).is_err());
    }
}

#[test]
fn mp3_xing_trim_and_cold_reservoir_seeks_match_ffmpeg() {
    // The reference is the decoded left channel of chart.mp3, 44.1 kHz.
    let checkpoints = [
        (0, 0),
        (127, -2),
        (257, -2),
        (4096, -173),
        (8191, 727),
        (16385, -1363),
        (33791, -904),
        (57599, -1558),
        (70561, 170),
        (84359, -165),
        (88199, 0),
    ];
    for (n, expected) in checkpoints.into_iter().rev() {
        let m = Movie::parse(Cow::Borrowed(MP3)).unwrap();
        assert_eq!(m.duration(), 2.);
        let mut player = Player::new(m.clone());
        prime(&mut player, n as f64 / 44100.);
        let mut track = m.track(player.position, 1.).unwrap();
        let sample = i32::from(track.next_sample().unwrap()[0]);
        assert!(
            (sample - expected).abs() <= 2,
            "frame {n} got {sample} expected {expected}"
        );
    }
    let m = Movie::parse(Cow::Borrowed(&MP3[20..])).unwrap();
    assert_eq!(m.duration(), 2.);
    let mut stream = m.track(0., 1.).unwrap();
    assert_eq!(core::iter::from_fn(|| stream.next_sample()).count(), 96000);
}

#[test]
fn mp3_rejects_bad_tags_rate_changes_and_truncated_frame_tables() {
    for (place, value) in [
        (6, 128),
        (20, 0),
        (21, 0xf3),
        (22, 0xf0),
        (63, 255),
        (67, 1),
        (228, 0),
        (230, 0x58),
        (231, 0xc0),
    ] {
        let mut data = MP3.to_vec();
        data[place] = value;
        assert!(Movie::parse(Cow::Owned(data)).is_err(), "offset {place}");
    }
}

#[test]
fn sample_rate_labels_keep_the_original_frequency_in_both_locales() {
    use orbita_abi::appearance::Language::{English, Russian};
    assert_eq!(super::sample_rate(Russian, 8000), "8 кГц");
    assert_eq!(super::sample_rate(Russian, 44100), "44,1 кГц");
    assert_eq!(super::sample_rate(English, 22050), "22.05 kHz");
    assert_eq!(super::sample_rate(English, 11025), "11.025 kHz");
    assert_eq!(super::sample_rate(English, 48001), "48.001 kHz");
    assert_eq!(super::layout(Russian, 2), "Стерео");
    assert_eq!(super::layout(English, 1), "Mono");
}
