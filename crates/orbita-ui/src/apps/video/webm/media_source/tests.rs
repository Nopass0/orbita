extern crate std;
use super::*;
use crate::apps::video::{Embedded, MediaSource, Movie, Player, webm::Cursor};
use crate::gfx::bitmap::crc32;

const VP8: &[u8] = include_bytes!("../../fixtures/chart-vp8.webm");
const VP9: &[u8] = include_bytes!("../../fixtures/chart-vp9.webm");
const AV1: &[u8] = include_bytes!("../../fixtures/chart-av1.webm");

fn first_byte_group(movie: &Movie) -> u32 {
    let cfg = movie.webm.as_ref().unwrap();
    let mut cursor = Cursor::new(movie, cfg, 0).unwrap();
    crc32(&cursor.packet(movie, cfg).unwrap().unwrap().yuv())
}

fn pcm(movie: &Movie, at: usize) -> i16 {
    pcm_from(movie, 0., at)
}

fn pcm_from(movie: &Movie, origin: f64, at: usize) -> i16 {
    let mut p = Player::new(movie.clone());
    p.pipeline.sound = true;
    // Compare matching seek positions. Opus requests begin with a
    // bounded decoder pre-roll rather than the full preceding clip.
    let mut out = movie.track(origin, 1.).unwrap();
    for sample in 0..at {
        if sample % 2400 == 0 {
            p.position = origin + sample as f64 / 48_000.;
            for _ in 0..24 {
                if !p.service(&mut crate::system::NullSystem).unwrap() {
                    assert!(!p.pipeline.waiting);
                    break;
                }
            }
        }
        out.next_sample().unwrap();
    }
    out.next_sample().unwrap()[0]
}

#[test]
fn webm_buffers_publish_real_partial_and_complete_clips_and_evict_the_first_gop() {
    fn send<T: Send>() {}
    send::<MediaSource>();
    for (src, split, codec, key, second, sample) in [
        (VP8, 12977, "VP8", 0xb7c64f7b, 0x0641a484, -2181i16),
        (VP9, 11138, "VP9", 0xb30e4131, 0x26d539d7, -1539i16),
        (AV1, 10777, "AV1", 0x88dd3e51, 0xe4e5d66b, -1539i16),
    ] {
        let mut source = MediaSource::webm();
        let Append::Ready(first) = source.append(0, &src[..split]).unwrap() else {
            panic!()
        };
        assert_eq!(first.0.frames.len(), 6);
        assert_eq!(first.0.codec(), codec);
        assert_eq!(first_byte_group(&first.0), key);
        let actual = pcm(&first.0, 14080);
        assert!(
            actual.abs_diff(sample) <= 1,
            "{codec} actual {actual} expected {sample}"
        );
        let mut live = Embedded::media_start(first, Some(2.));
        assert!((0.99..1.01).contains(&live.buffered()));
        std::println!("MSE {codec} first group {} s", live.buffered());
        live.play();
        live.seek(1.3);
        assert!(live.buffering());
        let Append::Ready(full) = source.append(0, &src[split..]).unwrap() else {
            panic!()
        };
        assert_eq!(full.0.frames.len(), 12);
        assert_eq!(full.0.duration(), 2.);
        assert!(live.media_extend(full, Some(2.)));
        assert!(!live.buffering());
        assert!(live.playing());
        assert_eq!(source.len(), src.len());
        assert!(source.remove_before(0.99).unwrap().is_none());
        let (offset, retained) = source
            .remove_before(1.3)
            .unwrap()
            .expect("second coded key");
        assert_eq!(offset, 1.);
        assert_eq!(first_byte_group(&retained.0), second);
        assert!(live.media_remove(offset, retained));
        assert!((live.position() - 1.3).abs() < 0.001);
        assert!((live.buffered() - 2.).abs() < 0.001);
        assert!(source.len() < src.len());
        assert!(matches!(source.close(), Ok(Append::End)));
        assert!(live.media_end());
        assert!(matches!(source.close(), Err(Fault::Closed)));
        assert!(matches!(source.append(0, &[]), Err(Fault::Closed)));
        assert!(matches!(source.remove_before(1.), Err(Fault::Closed)));
    }
}

#[test]
fn byte_at_a_time_across_headers_size_fields_blocks_and_trailer() {
    let mut source = MediaSource::webm();
    let mut ready = Vec::new();
    for (n, b) in VP9.iter().enumerate() {
        match source.append(0, core::slice::from_ref(b)).unwrap() {
            Append::Ready(frame) => ready.push((n + 1, frame.0.frames.len())),
            Append::More => {}
            Append::End => panic!(),
        }
    }
    assert_eq!(ready[0], (11138, 6));
    assert_eq!(ready[1].1, 12);
    assert_eq!(ready.len(), 2);
    assert_eq!(source.len(), VP9.len());
    assert!(matches!(source.close(), Ok(Append::End)));
    assert_eq!(source.len(), VP9.len());
}

fn unknown(mut input: Vec<u8>, at: usize) -> Vec<u8> {
    let h = Header::read(&input, at).unwrap().unwrap();
    set_size(&mut input[h.size..h.body], None).unwrap();
    input
}

#[test]
fn unknown_sized_segment_and_clusters_end_at_element_boundaries_and_eof() {
    let end = Header::read(VP9, 11138).unwrap().unwrap().end.unwrap();
    let data = unknown(unknown(unknown(VP9[..end].to_vec(), 36), 598), 11138);
    let mut source = MediaSource::webm();
    assert!(matches!(source.append(0, &data[..11140]), Ok(Append::More)));
    let Append::Ready(first) = source.append(0, &data[11140..]).unwrap() else {
        panic!()
    };
    assert_eq!(first.0.frames.len(), 6);
    let mut clip = Embedded::media_start(first, None);
    assert!((0.99..1.01).contains(&clip.buffered()));
    let Append::Ready(last) = source.close().unwrap() else {
        panic!()
    };
    assert_eq!(last.0.frames.len(), 12);
    assert_eq!(last.0.duration(), 2.);
    assert!(clip.media_extend(last, None));
    assert!(clip.media_end());
    assert_eq!(clip.buffered(), 2.);
    assert_eq!(source.len(), data.len());
}

#[test]
fn truncated_or_malformed_inputs_never_commit_corrupt_bytes() {
    for n in [
        0,
        1,
        4,
        7,
        33,
        37,
        42,
        57,
        392,
        601,
        11000,
        11138,
        11250,
        VP9.len() - 1,
    ] {
        let mut source = MediaSource::webm();
        source.append(0, &VP9[..n]).unwrap();
        assert!(matches!(source.close(), Err(Fault::Invalid)));
        assert_eq!(source.len(), n);
        source.append(0, &VP9[n..]).unwrap();
        assert!(matches!(source.close(), Ok(Append::End)));
    }
    for invalid in [
        &[0u8][..],
        &[0x80, 0][..],
        &[0x1a, 0x45, 0xdf, 0xa3, 0xff][..],
        &VP9[598..],
    ] {
        let mut source = MediaSource::webm();
        assert!(matches!(source.append(0, invalid), Err(Fault::Invalid)));
        assert_eq!(source.len(), 0);
    }
    let mut source = MediaSource::webm();
    assert!(matches!(source.append(1, VP9), Err(Fault::Invalid)));
    assert!(matches!(source.append(1, &[]), Err(Fault::Invalid)));
    assert!(matches!(
        source.append(0, &alloc::vec![0;MAX_APPEND+1]),
        Err(Fault::Limit)
    ));
    assert!(source.remove_before(f64::NAN).is_err());
    let mut corrupt = VP9[..11138].to_vec();
    corrupt[679] ^= 0xff;
    assert!(source.append(0, &corrupt).is_err());
    assert_eq!(source.len(), 0);
    assert!(matches!(
        source.append(0, &VP9[..11138]),
        Ok(Append::Ready(_))
    ));
    assert!(source.append(0, &VP9[..100]).is_err());
    assert_eq!(source.len(), 11138);
    assert!(matches!(
        source.append(0, &VP9[11138..]),
        Ok(Append::Ready(_))
    ));
}

const VIDEO: &[u8] = include_bytes!("../../fixtures/webm/paired-vp9.webm");
const OPUS: &[u8] = include_bytes!("../../fixtures/webm/paired-opus.webm");
const V1: usize = 4915;
const A1: usize = 6610;

#[test]
fn independent_webm_sources_share_one_clock_and_evict_without_losing_preroll() {
    for audio_first in [true, false] {
        let mut source = MediaSource::webm();
        source.separate_audio().unwrap();
        let mut order = [(0, VIDEO, V1), (1, OPUS, A1)];
        if audio_first {
            order.reverse();
        }
        let [(i, a, x), (j, b, y)] = order;
        assert!(matches!(source.append(i, &a[..x]), Ok(Append::More)));
        for group in b[..y - 2].chunks(201) {
            assert!(matches!(source.append(j, group), Ok(Append::More)));
        }
        let Append::Ready(first) = source.append(j, &b[y - 2..y]).unwrap() else {
            panic!()
        };
        assert_eq!(first.0.frames.len(), 6);
        assert_eq!(first.0.codec(), "VP9");
        assert_eq!(first_byte_group(&first.0), 0xb30e4131);
        assert!(pcm(&first.0, 14080).abs_diff(-1539) <= 1);
        let mut live = Embedded::media_start(first, Some(2.));
        assert!((0.99..1.01).contains(&live.buffered()));
        live.play();
        live.seek(1.5);
        assert!(live.buffering());
        assert!(matches!(source.append(i, &a[x..]), Ok(Append::More)));
        assert!(matches!(source.close(), Err(Fault::Invalid)));
        assert_eq!(source.len(), a.len() + y);
        let Append::Ready(full) = source.append(j, &b[y..]).unwrap() else {
            panic!()
        };
        assert_eq!(source.len(), VIDEO.len() + OPUS.len());
        assert_eq!(full.0.frames.len(), 12);
        assert_eq!(full.0.duration(), 2.);
        let second = pcm_from(&full.0, 1., 14080);
        assert!(live.media_extend(full, Some(2.)));
        assert!(!live.buffering() && live.playing());
        assert!(source.remove_before(0.98).unwrap().is_none());
        let (offset, tail) = source.remove_before(1.4).unwrap().expect("video key frame");
        assert_eq!(offset, 1.);
        assert_eq!(first_byte_group(&tail.0), 0x26d539d7);
        assert!(pcm(&tail.0, 14080).abs_diff(second) <= 1);
        assert!(live.media_remove(offset, tail));
        assert!((live.position() - 1.5).abs() < 0.001);
        assert!((live.buffered() - 2.).abs() < 0.001);
        assert!(source.len() < VIDEO.len() + OPUS.len());
        assert!(matches!(source.close(), Ok(Append::End)));
        assert!(live.media_end());
        assert!(matches!(source.separate_audio(), Err(Fault::Closed)));
    }
}

#[test]
fn paired_webm_rollback_cannot_leak_the_wrong_track_or_premature_audio() {
    let mut s = MediaSource::webm();
    assert!(matches!(s.append(0, OPUS), Err(Fault::Invalid)));
    assert_eq!(s.len(), 0);
    s.separate_audio().unwrap();
    assert!(matches!(s.separate_audio(), Err(Fault::Invalid)));
    assert!(matches!(s.append(0, VP9), Err(Fault::Invalid)));
    assert!(matches!(s.append(0, OPUS), Err(Fault::Invalid)));
    assert!(matches!(s.append(1, VIDEO), Err(Fault::Invalid)));
    assert!(matches!(s.append(2, OPUS), Err(Fault::Invalid)));
    assert!(matches!(
        s.append(1, &alloc::vec![0u8; MAX_APPEND + 1]),
        Err(Fault::Limit)
    ));
    assert_eq!(s.len(), 0);
    assert!(matches!(s.append(0, VIDEO), Ok(Append::More)));
    assert!(matches!(s.append(1, &OPUS[..A1]), Ok(Append::More)));
    assert_eq!(s.len(), VIDEO.len() + A1);
    assert!(matches!(s.close(), Err(Fault::Invalid)));
    assert!(matches!(s.append(1, &OPUS[A1..]), Ok(Append::Ready(_))));
    assert!(matches!(s.close(), Ok(Append::End)));
    let mut late = MediaSource::webm();
    assert!(matches!(late.append(0, &VIDEO[..V1]), Ok(Append::Ready(_))));
    assert!(matches!(late.separate_audio(), Err(Fault::Invalid)));
    let mut combined = MediaSource::webm();
    assert!(matches!(combined.append(0, &VP9[..598]), Ok(Append::More)));
    assert!(matches!(combined.separate_audio(), Err(Fault::Invalid)));
}

#[test]
fn paired_webm_unknown_final_clusters_are_sealed_together() {
    fn streaming(data: &[u8], second: usize) -> Vec<u8> {
        let body = Header::read(data, 0).unwrap().unwrap().end.unwrap();
        let end = Header::read(data, second).unwrap().unwrap().end.unwrap();
        unknown(unknown(data[..end].to_vec(), body), second)
    }
    let video = streaming(VIDEO, V1);
    let audio = streaming(OPUS, A1);
    let mut s = MediaSource::webm();
    assert!(matches!(s.append(0, &video[..386]), Ok(Append::More)));
    s.separate_audio().unwrap();
    assert!(matches!(s.append(1, &audio), Ok(Append::More)));
    assert!(matches!(s.append(0, &video[386..]), Ok(Append::Ready(_))));
    let Append::Ready(full) = s.close().unwrap() else {
        panic!()
    };
    assert_eq!(full.0.duration(), 2.);
    assert_eq!(full.0.frames.len(), 12);
    assert_eq!(s.len(), video.len() + audio.len());
}

// Extend only the Timestamp fields of the two fixture Clusters. Preserve
// all coded frames and Opus packets; recalculate the three affected sizes.
fn recording(bytes: &[u8], ticks: f64, starts: [u64; 2]) -> (Vec<u8>, usize) {
    let mut scan = Scan::default();
    scan.advance(bytes, &mut Vec::new(), false).unwrap();
    let segment = scan.segment.unwrap();
    assert_eq!(scan.count, 2);
    let mut out = bytes.to_vec();
    // All five FFmpeg fixtures use TimecodeScale 1 ms and a binary64 Duration.
    assert_eq!(&out[214..221], &[0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40]);
    assert_eq!(&out[235..238], &[0x44, 0x89, 0x88]);
    out[238..246].copy_from_slice(&ticks.to_be_bytes());
    let mut split = 0;
    for (at, stamp) in [(scan.previous, starts[1]), (scan.init, starts[0])] {
        let cluster = Header::read(&out, at).unwrap().unwrap();
        assert_eq!(cluster.id, CLUSTER);
        let time = Header::read(&out, cluster.body).unwrap().unwrap();
        assert_eq!(time.id, 0xe7);
        let extra = 8 - (time.end.unwrap() - time.body);
        out.splice(time.body..time.end.unwrap(), stamp.to_be_bytes());
        set_size(&mut out[time.size..time.body], Some(8)).unwrap();
        split = cluster.end.unwrap() + extra;
        set_size(
            &mut out[cluster.size..cluster.body],
            Some(split - cluster.body),
        )
        .unwrap();
    }
    let len = out.len() - segment.body;
    set_size(&mut out[segment.size..segment.body], Some(len)).unwrap();
    (out, split)
}

#[test]
fn long_webm_declarations_keep_only_real_local_frames_after_seek() {
    for (bytes, first_crc, next_crc) in
        [(VP9, 0xb30e4131, 0x26d539d7), (AV1, 0x88dd3e51, 0xe4e5d66b)]
    {
        let (stream, split) = recording(bytes, 7_200_000., [3_600_000, 3_601_001]);
        // The same header in an ordinary whole-file load is still too long.
        assert!(matches!(
            super::super::parse(Cow::Owned(stream.clone())),
            Err(super::super::Error::Limit)
        ));
        let mut source = MediaSource::webm();
        assert!(matches!(source.append(0, &stream[..243]), Ok(Append::More)));
        let Append::Ready(first) = source.append(0, &stream[243..split]).unwrap() else {
            panic!("no indexed first cluster")
        };
        assert_eq!(first.0.frames.len(), 6);
        assert_eq!(first_byte_group(&first.0), first_crc);
        let mut live = Embedded::media_start(first, Some(7200.));
        assert!((0.99..1.01).contains(&live.buffered()));
        live.play();
        live.seek(1.3);
        assert!(live.buffering());
        let Append::Ready(both) = source.append(0, &stream[split..]).unwrap() else {
            panic!("no indexed second cluster")
        };
        assert_eq!(both.0.frames.len(), 12);
        assert!(live.media_extend(both, Some(7200.)));
        let (origin, tail) = source.remove_before(1.3).unwrap().unwrap();
        assert_eq!(origin, 1.);
        assert_eq!(first_byte_group(&tail.0), next_crc);
        assert!(live.media_remove(origin, tail));
        assert!((live.position() - 1.3).abs() < 0.001);
        assert!((live.buffered() - 2.).abs() < 0.001);
        assert!(matches!(source.close(), Ok(Append::End)));
    }
}

#[test]
fn long_webm_separate_clocks_do_not_wrap_at_u32_milliseconds() {
    // The WebM timestamp epoch is independent of the relative browser clock.
    let zero = u64::from(u32::MAX) + 2300;
    let (video, v1) = recording(VIDEO, 4_294_967_000., [zero, zero + 1000]);
    let (audio, a1) = recording(OPUS, 4_294_967_000., [zero, zero + 1021]);
    let mut pair = MediaSource::webm();
    pair.separate_audio().unwrap();
    assert!(matches!(pair.append(1, &audio[..a1]), Ok(Append::More)));
    let Append::Ready(start) = pair.append(0, &video[..v1]).unwrap() else {
        panic!("audio and video clocks did not align")
    };
    assert_eq!(first_byte_group(&start.0), 0xb30e4131);
    assert!(pcm(&start.0, 14080).abs_diff(-1539) <= 1);
    assert!(matches!(pair.append(0, &video[v1..]), Ok(Append::More)));
    let Append::Ready(both) = pair.append(1, &audio[a1..]).unwrap() else {
        panic!("missing paired frames")
    };
    assert_eq!(both.0.duration(), 2.);
    let (origin, tail) = pair.remove_before(1.4).unwrap().unwrap();
    assert_eq!(origin, 1.);
    assert_eq!(first_byte_group(&tail.0), 0x26d539d7);
    assert!(matches!(pair.close(), Ok(Append::End)));
}

#[test]
fn long_webm_clock_failures_preserve_prior_data() {
    let mut source = MediaSource::webm();
    for (ticks, fault) in [
        (0., Fault::Invalid),
        (-1., Fault::Invalid),
        (f64::NAN, Fault::Invalid),
        (f64::INFINITY, Fault::Invalid),
        (f64::MAX, Fault::Invalid),
        (4_294_967_001., Fault::Limit),
    ] {
        let (data, _) = recording(VP9, ticks, [0, 1001]);
        assert_eq!(source.append(0, &data[..246]).err(), Some(fault));
        assert_eq!(source.len(), 0);
    }
    let (valid, split) = recording(VP9, 3_600_000., [2000, 3001]);
    assert!(matches!(
        source.append(0, &valid[..split]),
        Ok(Append::Ready(_))
    ));
    // A declared hour must not buy another hour of buffered frames. Test
    // an overlong window, a backwards timestamp and conversion overflow.
    for stamp in [603_001, 0, u64::MAX] {
        let (bad, start) = recording(VP9, 3_600_000., [2000, stamp]);
        assert_eq!(source.append(0, &bad[start..]).err(), Some(Fault::Invalid));
        assert_eq!(source.len(), split);
    }
    assert!(matches!(
        source.append(0, &valid[split..]),
        Ok(Append::Ready(_))
    ));
    assert!(matches!(source.close(), Ok(Append::End)));
    assert_eq!(interval(5, 4, 1.), Err(Fault::Invalid));
    assert_eq!(
        interval(0, 4_294_966_000_000_000, 1.),
        Ok((4_294_966., 4_294_967.))
    );
    assert_eq!(interval(0, 4_294_966_000_000_001, 1.), Err(Fault::Limit));
    assert_eq!(interval(0, 4_294_967_000_000_001, 1.), Err(Fault::Limit));
    assert_eq!(interval(u64::MAX - 1, u64::MAX, 1.), Err(Fault::Invalid));
}
