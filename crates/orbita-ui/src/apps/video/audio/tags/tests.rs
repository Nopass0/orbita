use super::*;
use alloc::{vec, vec::Vec};

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[path = "../../../../../../../scripts/fixtures/recording.rs"]
mod recording;

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn tagged_recording_decodes_the_same_frames_and_shares_only_local_art() {
    use crate::{
        apps::video::{Player, audio_card},
        gfx::bitmap::photos::Output,
        system::NullSystem,
    };
    let source = recording::chart();
    let plain = Movie::parse(Cow::Borrowed(include_bytes!("../../fixtures/chart.mp3"))).unwrap();
    let full = Movie::parse(Cow::Owned(source.clone())).unwrap();
    assert_eq!(plain.duration(), full.duration());
    let mut player = Player::new(full);
    player.playing = false;
    player.pipeline.want_tags = true;
    assert!(!player.service(&mut NullSystem).unwrap());
    assert!(!player.pipeline.want_tags);
    let details = player.pipeline.tags.as_ref().unwrap();
    assert_eq!(details.title, "Проверка стерео");
    assert_eq!(details.artist, "Orbita Lab");
    assert_eq!(details.album, "Ледник");
    let (_, picture) = details.cover.as_ref().unwrap();
    assert_eq!(picture.dimensions(), (512, 288));
    let [a, b] = details.palette.unwrap();
    assert_ne!(a, b);
    assert!(player.picture.is_none());
    assert!(!player.pipeline.sound && !player.playing);
    let Some(Output::Recording {
        duration,
        cover: Some((_, image)),
        labels: Some((title, artist)),
        signal,
    }) = audio_card(source)
    else {
        panic!("missing library cover")
    };
    assert_eq!(duration, plain.duration());
    assert!(signal.levels.is_none(), "artwork skips sample decoding");
    assert_eq!((signal.rate, signal.channels), (44100, 2));
    assert_eq!(
        (title.as_str(), artist.as_str()),
        ("Проверка стерео", "Orbita Lab")
    );
    let (w, h) = image.dimensions();
    assert!(w.max(h) <= 240 && w * h <= 32768);
}

#[test]
fn id3_utf16_and_invalid_frames_keep_transport_labels_bounded() {
    let mut frames = Vec::new();
    let text = "  Море   \n волны\u{202e}\u{2069}  ";
    let mut value = vec![1, 0xff, 0xfe];
    for c in text.encode_utf16() {
        value.extend_from_slice(&c.to_le_bytes());
    }
    frames.extend_from_slice(b"TIT2");
    frames.extend_from_slice(&(value.len() as u32).to_be_bytes());
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&value);
    let mut id3 = b"ID3\x03\0\0\0\0\0".to_vec();
    id3.push(frames.len() as u8);
    id3.extend_from_slice(&frames);
    let mut reader = Collector::default();
    id3::read(&id3, &mut reader).unwrap();
    assert_eq!(reader.tags.title, "Море волны");
    assert!(reader.tags.cover.is_none());
    drop(reader);
    for len in 0..id3.len() {
        let mut partial = Collector::default();
        let _ = id3::read(&id3[..len], &mut partial);
        assert!(partial.tags.title.is_empty());
    }
    id3[14..18].fill(255);
    assert!(id3::read(&id3, &mut Collector::default()).is_none());
    assert!(utf16(&[0, 216], true).is_none());
    assert!(utf16(&[0], false).is_none());
    assert!(label(" \0missing").is_empty());
    assert_eq!(label(&"x".repeat(4096)).len(), 128);
}

#[test]
fn malformed_or_linked_images_are_never_loaded() {
    for raw in [
        &b"https://example.test/cover.png"[..],
        b"file:///home/user/private.png",
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff",
    ] {
        let mut r = Collector::default();
        r.art(Cow::Borrowed(raw), true);
        assert!(r.finish(false).cover.is_none());
    }
    let mut r = Collector::default();
    r.field(b"TITLE", &[b'a'; TEXT_BYTES + 1]);
    r.field(b"Artist", b"\xff");
    assert!(r.tags.title.is_empty() && r.tags.artist.is_empty());
}

#[test]
fn comments_use_bounded_lengths_and_case_insensitive_keys() {
    let mut body = vec![0; 4];
    body.extend_from_slice(&3u32.to_le_bytes());
    for s in ["Title=Цвет", "ARTIST=Orbita", "album=Тест"] {
        body.extend_from_slice(&(s.len() as u32).to_le_bytes());
        body.extend_from_slice(s.as_bytes());
    }
    let mut r = Collector::default();
    comments::fields(&body, &mut r).unwrap();
    assert_eq!(r.tags.title, "Цвет");
    assert_eq!(r.tags.artist, "Orbita");
    assert_eq!(r.tags.album, "Тест");
    body[8..12].fill(0xff);
    assert!(comments::fields(&body, &mut Collector::default()).is_none());
}

#[test]
fn embedded_m4a_riff_webm_and_flac_labels_are_scoped_to_their_container() {
    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut buf = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        buf.extend_from_slice(kind);
        buf.extend_from_slice(payload);
        buf
    }
    let mut text = vec![0, 0, 0, 1, 0, 0, 0, 0];
    text.extend_from_slice("Каскад".as_bytes());
    let named = atom(b"\xa9nam", &atom(b"data", &text));
    let meta = atom(b"meta", &[vec![0; 4], atom(b"ilst", &named)].concat());
    let m4a = atom(b"moov", &atom(b"udta", &meta));
    let mut reader = Collector::default();
    super::super::super::mp4::tags(&m4a, &mut reader);
    assert_eq!(reader.tags.title, "Каскад");
    for n in 0..m4a.len() {
        let mut r = Collector::default();
        super::super::super::mp4::tags(&m4a[..n], &mut r);
        assert!(r.tags.title.is_empty());
    }

    let wave = b"RIFF\x1e\0\0\0WAVELIST\x12\0\0\0INFOIART\x06\0\0\0Orbit\0";
    let mut r = Collector::default();
    wav::read(wave, &mut r).unwrap();
    assert_eq!(r.tags.artist, "Orbit");

    fn ebml(id: &[u8], payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() < 127);
        [id, &[128 | payload.len() as u8], payload].concat()
    }
    let tags = ebml(
        &[0x67, 0xc8],
        &[
            ebml(&[0x45, 0xa3], b"ALBUM"),
            ebml(&[0x44, 0x87], b"Glacier"),
        ]
        .concat(),
    );
    let webm = ebml(
        &[0x18, 0x53, 0x80, 0x67],
        &ebml(&[0x12, 0x54, 0xc3, 0x67], &ebml(&[0x73, 0x73], &tags)),
    );
    let mut r = Collector::default();
    super::super::super::webm::tags(&webm, &mut r);
    assert_eq!(r.tags.album, "Glacier");

    let bitmap = include_bytes!("../../../../../../../assets/wallpapers/previews/glacier-arc.png");
    let mut block = Vec::new();
    block.extend_from_slice(&3u32.to_be_bytes());
    block.extend_from_slice(&9u32.to_be_bytes());
    block.extend_from_slice(b"image/png");
    block.extend_from_slice(&[0; 20]);
    block.extend_from_slice(&(bitmap.len() as u32).to_be_bytes());
    block.extend_from_slice(bitmap);
    let mut flac = b"fLaC".to_vec();
    flac.extend_from_slice(&(0x8600_0000 | block.len() as u32).to_be_bytes());
    flac.extend_from_slice(&block);
    let mut r = Collector::default();
    comments::flac(&flac, &mut r).unwrap();
    assert_eq!(r.finish(false).cover.unwrap().1.dimensions(), (96, 60));
}

#[cfg(all(
    feature = "system",
    any(not(target_os = "uefi"), target_feature = "sse2")
))]
#[test]
fn background_service_resolves_labels_and_drops_visibility_when_the_session_ends() {
    use crate::apps::video::VideoApp;
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/metadata.mp3";
    sys.write_file(path, &recording::chart()).unwrap();
    let mut app = VideoApp::new(Some(path), sys.as_mut());
    assert_eq!(app.playing_item().unwrap().0, "metadata.mp3");
    assert!(app.playing_cover().is_none());
    for n in 0..12 {
        app.service_audio(sys.as_mut(), n as f64 * 0.01, true, true);
        if app.playing_cover().is_some() {
            break;
        }
    }
    assert_eq!(app.playing_item().unwrap().0, "Проверка стерео");
    assert_eq!(app.playing_artist(), Some("Orbita Lab"));
    assert_eq!(app.playing_cover().unwrap().1.dimensions(), (512, 288));
    app.toggle_playback();
    assert!(!app.playing_item().unwrap().1);
    assert!(app.suspend(true));
    assert!(app.playing_cover().is_none() && app.playing_artist().is_none());
}
