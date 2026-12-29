mod opus;

use super::*;
use crate::apps::video::Embedded;
use alloc::vec;

const INIT: &[u8] = include_bytes!("../../fixtures/hls/init.mp4");
const A: &[u8] = include_bytes!("../../fixtures/hls/part0.m4s");
const B: &[u8] = include_bytes!("../../fixtures/hls/part1.m4s");
const VIDEO: &[u8] = include_bytes!("../../fixtures/dash/init-0.m4s");
const AUDIO: &[u8] = include_bytes!("../../fixtures/dash/init-1.m4s");
const V0: &[u8] = include_bytes!("../../fixtures/dash/part-0-1.m4s");
const V1: &[u8] = include_bytes!("../../fixtures/dash/part-0-2.m4s");
const S0: &[u8] = include_bytes!("../../fixtures/dash/part-1-1.m4s");
const S1: &[u8] = include_bytes!("../../fixtures/dash/part-1-2.m4s");
const S2: &[u8] = include_bytes!("../../fixtures/dash/part-1-3.m4s");

fn ready(change: Result<Append>) -> Prefix {
    match change.unwrap() {
        Append::Ready(p) => p,
        _ => panic!("a complete aligned group should be ready"),
    }
}

fn more(change: Result<Append>) {
    assert!(matches!(change, Ok(Append::More)));
}

#[test]
fn incremental_boxes_do_not_publish_incomplete_payloads_or_advance_a_paused_clock() {
    fn send<T: Send>() {}
    send::<MediaSource>();
    send::<Append>();
    let mut source = MediaSource::new();
    for byte in INIT {
        more(source.append(0, core::slice::from_ref(byte)));
    }
    assert_eq!(source.len(), INIT.len());
    assert!(matches!(source.close(), Err(Fault::Invalid)));
    for part in A[..A.len() - 1].chunks(29) {
        more(source.append(0, part));
    }
    assert!(matches!(source.close(), Err(Fault::Invalid)));
    let first = ready(source.append(0, &A[A.len() - 1..]));
    assert_eq!(first.0.frames.len(), 6);
    assert_eq!(first.0.time(6), 1.);
    // DTS of the packet boundary precedes the last frame's displayed
    // timestamp. Audio is only complete for the first two thirds.
    assert!((0.66..0.70).contains(&first.0.duration()));
    let mut player = Embedded::media_start(first, Some(2.));
    assert_eq!(player.duration(), 2.);
    assert!(player.loading() && player.muted() && !player.playing());
    player.play();
    player.seek(1.4);
    assert!(player.buffering() && player.playing());
    player.pause();
    more(source.append(0, &B[..7]));
    assert!(matches!(source.close(), Err(Fault::Invalid)));
    let second = ready(source.append(0, &B[7..]));
    assert!(player.media_extend(second, None));
    assert_eq!(player.position(), 1.4);
    assert!(!player.buffering() && !player.playing());
    assert_eq!(player.buffered(), 2.);
    let charged = source.len();
    assert!(matches!(source.close(), Ok(Append::End)));
    assert_eq!(source.len(), charged);
    assert!(source.tracks.iter().all(|t| t.bytes.capacity() == 0));
    assert!(player.media_end() && !player.loading());
    assert!(!player.media_end());
    assert!(matches!(source.append(0, B), Err(Fault::Closed)));
    assert!(matches!(source.close(), Err(Fault::Closed)));
    assert!(matches!(source.remove_before(1.), Err(Fault::Closed)));
}

#[test]
fn paired_sources_wait_for_aac_across_unequal_fragment_boundaries() {
    let mut source = MediaSource::new();
    source.separate_audio().unwrap();
    assert!(matches!(source.separate_audio(), Err(Fault::Invalid)));
    assert!(matches!(source.append(0, INIT), Err(Fault::Invalid)));
    assert!(matches!(source.append(0, AUDIO), Err(Fault::Invalid)));
    assert!(matches!(source.append(1, VIDEO), Err(Fault::Invalid)));
    assert_eq!(source.len(), 0);
    more(source.append(1, AUDIO));
    more(source.append(0, VIDEO));
    more(source.append(0, V0));
    more(source.append(1, S0));
    let first = ready(source.append(1, S1));
    assert_eq!(first.0.duration(), 1.);
    let mut player = Embedded::media_start(first, None);
    assert_eq!(player.duration(), 1.);
    assert_eq!(player.size(), (96, 64));
    assert!(player.has_audio());
    player.set_muted(false);
    assert!(player.set_rate(0.5));
    player.play();
    more(source.append(0, V1));
    assert!(matches!(source.close(), Err(Fault::Invalid)));
    let second = ready(source.append(1, S2));
    assert!(player.media_extend(second, Some(2.)));
    assert!(player.playing() && !player.muted());
    assert_eq!(player.rate(), 0.5);
    assert_eq!(player.duration(), 2.);
    let total = source.len();
    player.seek(1.4);
    let (origin, next) = source
        .remove_before(1.1)
        .unwrap()
        .expect("independent second group");
    assert_eq!(origin, 1.);
    assert_eq!(source.len(), total - V0.len() - S0.len());
    assert_eq!(next.0.frames.len(), 6);
    assert!(player.media_remove(origin, next));
    assert_eq!(player.position(), 1.4);
    assert!(player.playing() && !player.muted());
    assert_eq!(player.rate(), 0.5);
    assert_eq!(player.buffered(), 2.);
    player.seek(0.);
    assert_eq!(player.position(), 1.);
    assert!(matches!(source.close(), Ok(Append::End)));
    assert!(player.media_end());
}

#[test]
fn multiplexed_eviction_rechecks_the_retained_idr_and_preserves_the_presentation_epoch() {
    let mut source = MediaSource::new();
    more(source.append(0, INIT));
    let mut player = Embedded::media_start(ready(source.append(0, A)), None);
    assert!(source.remove_before(3.).unwrap().is_none());
    assert!(player.media_extend(ready(source.append(0, B)), None));
    assert!(source.remove_before(0.99).unwrap().is_none());
    assert!(matches!(
        source.remove_before(f64::NAN),
        Err(Fault::Invalid)
    ));
    let (origin, next) = source
        .remove_before(1.)
        .unwrap()
        .expect("the second moof starts at an IDR");
    assert_eq!(source.len(), INIT.len() + B.len());
    assert!(player.media_remove(origin, next));
    assert_eq!(player.position(), 1.);
    assert_eq!(player.duration(), 2.);
    assert!(matches!(source.close(), Ok(Append::End)));
    assert!(player.media_end());
}

#[test]
fn invalid_or_repeated_packets_leave_the_previous_prefix_untouched() {
    let mut source = MediaSource::new();
    assert!(matches!(source.append(2, INIT), Err(Fault::Invalid)));
    assert!(matches!(source.append(1, AUDIO), Err(Fault::Invalid)));
    assert!(matches!(source.append(0, A), Err(Fault::Invalid)));
    let mut drm = INIT.to_vec();
    drm.extend_from_slice(b"\0\0\0\x08pssh");
    assert!(matches!(source.append(0, &drm), Err(Fault::Invalid)));
    assert_eq!(source.len(), 0);
    let first = ready(source.append(0, &[INIT, A].concat()));
    assert!(first.0.has_audio());
    let count = source.len();
    assert!(matches!(source.separate_audio(), Err(Fault::Invalid)));
    assert!(matches!(source.append(0, INIT), Err(Fault::Invalid)));
    assert!(matches!(source.append(0, A), Err(Fault::Invalid)));
    assert!(matches!(
        source.append(0, b"\0\0\0\0mdat"),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        source.append(0, b"\0\0\0\x07mdat"),
        Err(Fault::Invalid)
    ));
    assert_eq!(source.len(), count);
    assert_eq!(ready(source.append(0, B)).0.duration(), 2.);
    assert!(matches!(source.close(), Ok(Append::End)));
}

#[test]
fn length_counts_both_init_segments_and_rejects_huge_or_truncated_boxes() {
    let mut source = MediaSource::new();
    assert!(matches!(
        source.append(0, &vec![0; MAX_APPEND + 1]),
        Err(Fault::Limit)
    ));
    let mut large = [0u8; 16];
    large[3] = 1;
    large[4..8].copy_from_slice(b"free");
    large[8..].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(matches!(source.append(0, &large), Err(Fault::Limit)));
    assert_eq!(source.len(), 0);
    source.separate_audio().unwrap();
    more(source.append(0, VIDEO));
    more(source.append(1, AUDIO));
    assert_eq!(source.len(), VIDEO.len() + AUDIO.len());
    let mut block = vec![0; MAX_APPEND];
    block[..4].copy_from_slice(&(MAX_APPEND as u32).to_be_bytes());
    block[4..8].copy_from_slice(b"free");
    for _ in 0..15 {
        more(source.append(1, &block));
    }
    let n = source.len();
    assert!(matches!(source.append(0, &block), Err(Fault::Limit)));
    assert_eq!(source.len(), n);
    assert!(matches!(source.close(), Err(Fault::Invalid)));
}

#[test]
fn video_only_and_multiple_concatenated_fragments_are_supported() {
    let mut source = MediaSource::new();
    let output = ready(source.append(0, &[VIDEO, V0, V1].concat()));
    assert!(!output.0.has_audio());
    assert_eq!(output.0.duration(), 2.);
    let mut player = Embedded::media_start(output, Some(f64::NAN));
    assert!(player.loading() && !player.playing());
    assert_eq!(player.duration(), 2.);
    assert!(matches!(source.close(), Ok(Append::End)));
    assert!(player.media_end());
}

struct PacketFilm {
    codec: &'static str,
    config: &'static [u8; 4],
    original: &'static [u8],
    init: &'static [u8],
    first: &'static [u8],
    last: &'static [u8],
}

const FILMS: [PacketFilm; 2] = [
    PacketFilm {
        codec: "VP9",
        config: b"vpcC",
        original: include_bytes!("../../fixtures/chart-vp9.mp4"),
        init: include_bytes!("../../fixtures/fmp4/vp9/init-0.m4s"),
        first: include_bytes!("../../fixtures/fmp4/vp9/part-0-1.m4s"),
        last: include_bytes!("../../fixtures/fmp4/vp9/part-0-2.m4s"),
    },
    PacketFilm {
        codec: "AV1",
        config: b"av1C",
        original: include_bytes!("../../fixtures/chart-av1.mp4"),
        init: include_bytes!("../../fixtures/fmp4/av1/init-0.m4s"),
        first: include_bytes!("../../fixtures/fmp4/av1/part-0-1.m4s"),
        last: include_bytes!("../../fixtures/fmp4/av1/part-0-2.m4s"),
    },
];

fn decoded_frames(movie: &Movie) -> Vec<u32> {
    use crate::{apps::video::Player, gfx::bitmap::crc32};
    let mut player = Player::new(movie.clone());
    (0..movie.frames.len())
        .map(|i| {
            player.seek(movie.time(i));
            player.decode().unwrap();
            let frame = player.picture.as_ref().unwrap();
            assert_eq!(frame.index, i);
            crc32(&frame.image.encode_png().unwrap())
        })
        .collect()
}

#[test]
fn fmp4_vp9_and_av1_decode_each_prefix_and_the_evicted_window_with_aac() {
    for film in FILMS {
        let original = Movie::parse(Cow::Borrowed(film.original)).unwrap();
        let expected = decoded_frames(&original);
        assert_eq!(expected.len(), 12);
        let mut source = MediaSource::new();
        source.separate_audio().unwrap();
        more(source.append(1, AUDIO));
        more(source.append(1, S0));
        for part in film.init.chunks(11) {
            more(source.append(0, part));
        }
        more(source.append(0, film.first));
        let first = ready(source.append(1, S1));
        assert_eq!(first.0.codec(), film.codec);
        assert_eq!(first.0.audio_description(), " + AAC");
        assert_eq!(decoded_frames(&first.0), expected[..6]);
        let mut player = Embedded::media_start(first, Some(2.));
        assert_eq!(player.buffered(), 1.);
        player.play();
        player.seek(1.25);
        assert!(player.buffering());
        more(source.append(1, S2));
        let (head, tail) = film.last.split_at(film.last.len() - 1);
        more(source.append(0, head));
        assert!(matches!(source.close(), Err(Fault::Invalid)));
        let full = ready(source.append(0, tail));
        assert_eq!(decoded_frames(&full.0), expected);
        assert!(player.media_extend(full, Some(2.)));
        assert!(player.playing() && !player.buffering());
        let bytes = source.len();
        let (origin, retained) = source.remove_before(1.25).unwrap().unwrap();
        assert_eq!(origin, 1.);
        assert_eq!(source.len(), bytes - film.first.len() - S0.len());
        assert_eq!(decoded_frames(&retained.0), expected[6..]);
        assert!(player.media_remove(origin, retained));
        assert_eq!((player.position(), player.buffered()), (1.25, 2.));
        assert!(player.playing() && player.has_audio());
        assert!(matches!(source.close(), Ok(Append::End)));
        assert!(player.media_end());
    }
}

fn body_at(data: &[u8], kind: &[u8; 4]) -> usize {
    data.windows(4).position(|b| b == kind).unwrap() + 4
}

#[test]
fn fmp4_packet_tracks_reject_bad_init_and_bad_payload_without_losing_the_prefix() {
    for film in FILMS {
        let mut source = MediaSource::new();
        let mut init = film.init.to_vec();
        init[body_at(film.init, film.config)] = 0xff;
        assert!(matches!(source.append(0, &init), Err(Fault::Invalid)));
        assert_eq!(source.len(), 0);
        let first = ready(source.append(0, &[film.init, film.first].concat()));
        assert!(!first.0.has_audio());
        let bytes = source.len();
        let mut packet = film.last.to_vec();
        packet[body_at(film.last, b"mdat")] = 0xff;
        assert!(matches!(source.append(0, &packet), Err(Fault::Invalid)));
        assert!(matches!(source.append(0, film.first), Err(Fault::Invalid)));
        assert_eq!(source.len(), bytes);
        let full = ready(source.append(0, film.last));
        assert_eq!(full.0.duration(), 2.);
        assert!(matches!(source.close(), Ok(Append::End)));
    }
}

#[test]
fn fmp4_vp9_sync_flag_cannot_make_a_dependent_picture_a_seek_point() {
    let film = &FILMS[0];
    let mut source = MediaSource::new();
    let _ = ready(source.append(0, &[film.init, film.first].concat()));
    let mut dependent = film.last.to_vec();
    // Keep the trun sync flag but mark the coded picture as inter.
    dependent[body_at(film.last, b"mdat")] |= 4;
    let _ = ready(source.append(0, &dependent));
    let bytes = source.len();
    assert!(source.remove_before(1.).unwrap().is_none());
    assert_eq!(source.len(), bytes);
}
