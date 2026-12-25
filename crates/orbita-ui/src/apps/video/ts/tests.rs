use super::*;
use crate::apps::video::{Embedded, Player, pcm::Sound};
use crate::system::NullSystem;
use alloc::borrow::Cow;

const PART0: &[u8] = include_bytes!("../fixtures/hls/ts0.ts");
const PART1: &[u8] = include_bytes!("../fixtures/hls/ts1.ts");
fn fixture() -> Vec<u8> {
    [PART0, PART1].concat()
}

fn ready(p: &mut Player) {
    for _ in 0..24 {
        if !p.service(&mut NullSystem).unwrap() {
            assert!(!p.pipeline.waiting);
            return;
        }
    }
    panic!("decoder did not complete a pending frame");
}

#[test]
fn ts_reorders_b_frames_and_matches_mp4_pixels_and_aac_after_random_seeks() {
    let embedded = Embedded::parse(fixture()).unwrap();
    assert_eq!(embedded.size(), (96, 64));
    assert_eq!(embedded.duration(), 2.);
    assert!(!embedded.playing());
    let movie = Movie::parse(Cow::Owned(fixture())).unwrap();
    assert_eq!((movie.width, movie.height, movie.fps), (96, 64, 6.));
    assert_eq!(movie.duration(), 2.);
    assert_eq!(movie.frames.len(), 12);
    let Some(Sound::Aac(a)) = &movie.audio else {
        panic!("missing AAC track")
    };
    assert_eq!((a.rate, a.skip, a.silence), (44_100, 1024, 0));
    let mut p = Player::new(movie);
    let mut mp4 =
        Player::new(Movie::parse(Cow::Borrowed(include_bytes!("../fixtures/chart.mp4"))).unwrap());
    p.pipeline.sound = true;
    mp4.pipeline.sound = true;
    for index in [0, 6, 2, 11, 4, 1, 10, 3, 7, 5, 8, 9] {
        let position = p.movie.time(index);
        assert_eq!(position, mp4.movie.time(index));
        p.seek(position);
        mp4.seek(position);
        ready(&mut p);
        ready(&mut mp4);
        let picture = |p: &Player| p.picture.as_ref().unwrap().image.encode_png().unwrap();
        assert_eq!(picture(&p), picture(&mp4));
        let mut track = p.movie.track(position, 1.).unwrap();
        let mut expected = mp4.movie.track(position, 1.).unwrap();
        for _ in 0..500 {
            assert_eq!(track.next_sample(), expected.next_sample());
        }
    }
}

#[test]
fn rejects_malformed_tables_transport_errors_and_mixed_segments() {
    assert!(parse(PART0).is_ok());
    for bad in [0, 1, SIZE - 1, SIZE, SIZE * 3, PART0.len() - 1] {
        assert!(parse(&PART0[..bad]).is_err());
    }
    assert!(parse(&[PART0, PART0].concat()).is_err());
    assert!(parse(&[PART1, PART0].concat()).is_err());
    for (offset, xor) in [
        (0, 1),
        (1, 0x80),
        (3, 0x40),
        (SIZE + 4, 0xf0),
        (SIZE + 18, 0x01),
        (2 * SIZE + 11, 1),
        (2 * SIZE + 19, 0x01),
        (3 * SIZE + 4, 0xff),
        (4 * SIZE + 3, 0x01),
        (3 * SIZE + 18, 0x10),
        (3 * SIZE + 21, 1),
    ] {
        let mut b = fixture();
        b[offset] ^= xor;
        assert!(parse(&b).is_err(), "mutation {offset}");
    }
    let missing = [&PART0[..SIZE * 5], &PART0[SIZE * 6..], PART1].concat();
    assert!(parse(&missing).is_err());
}

#[test]
fn rejects_clock_and_decoder_reconfiguration_mid_stream() {
    let mut bytes = fixture();
    let at = bytes
        .windows(5)
        .rposition(|s| s == [0, 0, 1, 0x67, 0x64])
        .unwrap();
    bytes[at + 5] ^= 1;
    assert!(parse(&bytes).is_err());
    let mut bytes = fixture();
    let at = bytes
        .windows(3)
        .position(|b| b == [0xff, 0xf1, 0x50])
        .unwrap();
    bytes[at + 2] |= 0x80;
    assert!(parse(&bytes).is_err());
}
