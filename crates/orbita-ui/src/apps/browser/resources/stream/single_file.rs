//! HLS byte ranges take the normal document queue and AP index route.
use super::*;
use crate::system::{DemoSystem, HttpProgress};
use alloc::format;

const PAGE: &str = "https://example.test/v/index.m3u8";
const HEADER: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n";

fn sample(mapped: bool) -> (String, Vec<u8>) {
    let mut text = String::from(HEADER);
    let mut bytes = Vec::new();
    let parts: [&[u8]; 2] = if mapped {
        let header = include_bytes!("../../../video/fixtures/hls/init.mp4");
        text += &format!(
            "#EXT-X-MAP:URI=\"body?q=123\",BYTERANGE=\"{}@0\"\n",
            header.len()
        );
        bytes.extend_from_slice(header);
        [
            include_bytes!("../../../video/fixtures/hls/part0.m4s"),
            include_bytes!("../../../video/fixtures/hls/part1.m4s"),
        ]
    } else {
        [
            include_bytes!("../../../video/fixtures/hls/ts0.ts"),
            include_bytes!("../../../video/fixtures/hls/ts1.ts"),
        ]
    };
    for part in parts {
        text += &format!(
            "#EXTINF:1,\n#EXT-X-BYTERANGE:{}@{}\nbody?q=123\n",
            part.len(),
            bytes.len()
        );
        bytes.extend_from_slice(part);
    }
    (text + "#EXT-X-ENDLIST\n", bytes)
}

fn plan(text: &str) -> (Playlist, Request) {
    let mut resources = Resources::default();
    assert!(resources.begin_playlist(7, PAGE, text.as_bytes()));
    assert_eq!(resources.attempts, 1);
    assert_eq!(resources.queue.len(), 1);
    let request = resources.queue.pop_front().unwrap();
    assert_eq!(request.url, "https://example.test/v/body?q=123");
    assert!(request.role == Role::Part);
    (resources.playlist.take().unwrap(), request)
}

fn movie(text: &str, bytes: Vec<u8>) -> Option<Embedded> {
    let (mut playlist, request) = plan(text);
    if !playlist.accept(&request, bytes) {
        return None;
    }
    assert!(playlist.urls.is_empty() && playlist.chunks.is_empty());
    let (_, mut job) = playlist.pending.take().unwrap();
    match job.poll(DemoSystem::boxed().as_mut()) {
        Poll::Ready(Ok(Some(Indexed::Stream(index)))) => {
            Some(Embedded::initial(index, playlist.seconds, true))
        }
        Poll::Ready(Ok(None)) => None,
        _ => panic!("unexpected index job result"),
    }
}

#[test]
fn one_get_and_one_index_supply_all_frames_audio_and_seek() {
    for mapped in [false, true] {
        let (text, bytes) = sample(mapped);
        let size = text.len() + bytes.len();
        let mut doc = Document::html("<video controls src='index.m3u8'></video>", true).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, super::super::Preferences::default());
        let manifest = r.queue.pop_front().unwrap();
        assert!(manifest.role == Role::Movie);
        let key = manifest.key;
        r.receive(
            &mut doc,
            manifest,
            200,
            PAGE.into(),
            "application/vnd.apple.mpegurl",
            text.into_bytes(),
        );
        let request = r.queue.pop_front().unwrap();
        assert!(request.role == Role::Part && request.range.is_none());
        assert_eq!(request.url, "https://example.test/v/body?q=123");
        assert_eq!(request.key, key);
        assert!(r.queue.is_empty());
        let url = request.url.clone();
        r.receive(
            &mut doc,
            request,
            200,
            url,
            if mapped { "video/mp4" } else { "video/mp2t" },
            bytes,
        );
        let stream = r.playlist.as_ref().unwrap();
        assert!(stream.indexing() && stream.urls.is_empty() && stream.chunks.is_empty());
        r.poll_prefix(DemoSystem::boxed().as_mut(), &mut doc);
        assert_eq!((r.attempts, r.used, r.failures), (2, size, 0));
        assert!(r.playlist.is_none() && r.queue.is_empty());
        let Some(Surface::Movie(clip)) = r.surfaces.get_mut(&key) else {
            panic!("missing HLS video surface")
        };
        assert!(clip.has_audio() && clip.muted() && !clip.loading() && !clip.playing());
        assert!((clip.duration() - 2.).abs() < 0.001);
        clip.play();
        clip.seek(1.5);
        assert!(clip.playing() && (clip.position() - 1.5).abs() < 0.001);
    }
}

#[test]
fn a_partial_response_wrong_length_or_split_mp4_box_is_not_playable() {
    let (text, mut bytes) = sample(true);
    let (stream, request) = plan(&text);
    let reply = |status, content_range| HttpProgress::Complete {
        url: request.url.clone(),
        status,
        content_type: "video/mp4".into(),
        wire_length: None,
        content_range,
        body: Vec::new(),
    };
    let range = orbita_web::ByteRange::parse("bytes=0-1")
        .unwrap()
        .response(206, "bytes 0-1/4")
        .unwrap();
    assert!(stream.accepts_reply(&request, &reply(200, None)));
    assert!(!stream.accepts_reply(&request, &reply(206, Some(range))));
    assert!(!stream.accepts_reply(&request, &reply(200, Some(range))));
    assert!(movie(&text, bytes[1..].to_vec()).is_none());
    let a = include_bytes!("../../../video/fixtures/hls/init.mp4").len();
    let b = include_bytes!("../../../video/fixtures/hls/part0.m4s").len();
    let split = text
        .replace(&format!("{a}@0"), &format!("{}@0", a - 1))
        .replace(&format!("{b}@{a}"), &format!("{}@{}", b + 1, a - 1));
    assert!(movie(&split, bytes.clone()).is_none());
    bytes.push(0);
    assert!(movie(&text, bytes).is_none());
    let (text, mut bytes) = sample(false);
    bytes[include_bytes!("../../../video/fixtures/hls/ts0.ts").len()] = 0;
    assert!(movie(&text, bytes).is_none());
}

#[test]
fn mismatched_sources_and_spent_budgets_cannot_enqueue_media() {
    let (text, bytes) = sample(true);
    let too_large = format!(
        "{HEADER}#EXT-X-MAP:URI=\"a\",BYTERANGE=\"8@0\"\n#EXTINF:1,\n#EXT-X-BYTERANGE:{}@8\na\n#EXT-X-ENDLIST\n",
        orbita_web::HTTP_BODY_BYTES
    );
    for (input, used, attempts) in [
        (text.replace("body?q=123", "https://else.test/a"), 0, 0),
        (text.replacen("body?q=123", "other", 1), 0, 0),
        (too_large, 0, 0),
        (text.clone(), super::super::TOTAL - bytes.len() + 1, 0),
        (text, 0, super::super::REQUESTS),
    ] {
        let mut resources = Resources::default();
        resources.used = used;
        resources.attempts = attempts;
        assert!(!resources.begin_playlist(7, PAGE, input.as_bytes()));
        assert!(resources.queue.is_empty() && resources.playlist.is_none());
        assert_eq!(resources.attempts, attempts);
    }
}
