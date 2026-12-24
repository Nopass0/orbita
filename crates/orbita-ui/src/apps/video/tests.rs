use super::{avi::DEMO, *};
use crate::{
    apps::AppCx,
    geom::{Rect, Vec2},
    input::{FrameInput, Key, KeyEvent, MouseButtons},
    shell::{Settings, Stats},
    system::NullSystem,
    ui::Ui,
};
use alloc::{borrow::Cow, sync::Arc, vec, vec::Vec};
use orbita_abi::appearance::Language;

fn demo() -> Movie {
    Movie::parse(Cow::Borrowed(DEMO)).unwrap()
}

fn offset(bytes: &[u8], tag: &[u8]) -> usize {
    bytes.windows(tag.len()).position(|w| w == tag).unwrap()
}

#[test]
fn real_mjpeg_frames_decode_in_arbitrary_order() {
    let m = demo();
    assert_eq!(
        (m.width, m.height, m.fps, m.duration()),
        (192, 108, 12., 4.)
    );
    assert_eq!(m.at(m.duration()), 47);
    let first = m.picture(0).unwrap();
    let last = m.picture(47).unwrap();
    let sample = |image: &crate::gfx::bitmap::BitmapWallpaper| {
        let mut pixels = [0u32; 16 * 9];
        assert!(image.blit_preview(&mut pixels, (16, 9, 16), [0, 0, 16, 9], [0, 0, 16, 9]));
        pixels
    };
    assert_ne!(first.identity, last.identity);
    assert_ne!(sample(&first.image), sample(&last.image));
    for index in 0..48 {
        let pic = m.picture(index).unwrap();
        assert_eq!(pic.image.dimensions(), (192, 108));
    }
    assert!(matches!(m.picture(48), Err(Error::Frame)));
}

#[test]
fn malformed_chunk_boundaries_and_limiting_dimensions_are_rejected() {
    for len in [0, 1, 7, 8, 9, 11, 12, 128, 1024, DEMO.len() - 1] {
        assert!(matches!(
            Movie::parse(Cow::Borrowed(&DEMO[..len])),
            Err(Error::Format)
        ));
    }
    let strf = offset(DEMO, b"strf") + 8;
    let strh = offset(DEMO, b"strh") + 8;
    let movi = offset(DEMO, b"movi") + 4;
    for (at, value, error) in [
        (movi + 4, [0xff; 4], Error::Format),
        (movi + 8, [0; 4], Error::Frame),
        (strf + 16, *b"H264", Error::Codec),
        (strf + 4, 1921u32.to_le_bytes(), Error::Limit),
        (strh + 20, [0; 4], Error::Format),
        (strh + 24, 61u32.to_le_bytes(), Error::Limit),
    ] {
        let mut bytes = DEMO.to_vec();
        bytes[at..at + 4].copy_from_slice(&value);
        assert_eq!(Movie::parse(Cow::Owned(bytes)).err(), Some(error));
    }
    assert!(matches!(
        Movie::parse(Cow::Owned(vec![0; 8 * 1024 * 1024 + 1])),
        Err(Error::Limit)
    ));
    // A valid JPEG cannot silently substitute dimensions for the stream.
    let mut bytes = DEMO.to_vec();
    bytes[strf + 4..strf + 8].copy_from_slice(&320u32.to_le_bytes());
    assert!(matches!(
        Movie::parse(Cow::Owned(bytes)).unwrap().picture(0),
        Err(Error::Frame)
    ));
}

#[test]
fn interleaved_chunks_odd_padding_held_frames_and_record_lists() {
    let movi = offset(DEMO, b"movi") + 4;
    let size = u32::from_le_bytes(DEMO[movi + 4..movi + 8].try_into().unwrap()) as usize;
    let first = &DEMO[movi..movi + 8 + size + (size & 1)];
    // Discard the original idx1 table and all but the first frame.
    let mut bytes = DEMO[..movi].to_vec();
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&((4 + first.len() + 10 + 8) as u32).to_le_bytes());
    bytes.extend_from_slice(b"rec ");
    bytes.extend_from_slice(b"01wb\x01\0\0\0x\0");
    bytes.extend_from_slice(first);
    bytes.extend_from_slice(b"00dc\0\0\0\0");
    let len = bytes.len();
    bytes[4..8].copy_from_slice(&((len - 8) as u32).to_le_bytes());
    bytes[movi - 8..movi - 4].copy_from_slice(&((len + 4 - movi) as u32).to_le_bytes());
    let m = Movie::parse(Cow::Owned(bytes)).unwrap();
    assert_eq!(m.at(10.), 1);
    assert_eq!(
        m.picture(0).unwrap().identity,
        m.picture(1).unwrap().identity
    );
}

#[test]
fn player_skips_late_frames_holds_paused_bitmap_and_loops_by_media_time() {
    let mut p = Player::new(demo());
    p.tick(100., false);
    p.tick(102., false);
    p.decode().unwrap();
    let frame = p.picture.as_ref().unwrap();
    assert_eq!(frame.index, 24);
    let image = frame.image.clone();
    p.toggle();
    p.tick(200., false);
    p.decode().unwrap();
    assert!(Arc::ptr_eq(&image, &p.picture.as_ref().unwrap().image));
    p.step(-1);
    p.decode().unwrap();
    assert_eq!(p.picture.as_ref().unwrap().index, 23);
    p.step(1);
    p.toggle();
    p.speed = SPEEDS.len() - 1;
    p.tick(201., true);
    assert_eq!(p.position, 2.);
    p.tick(202., false);
    assert_eq!(p.position, 4.);
    assert!(!p.playing);
    p.toggle();
    assert_eq!(p.position, 0.);
    p.repeat = true;
    p.tick(207.5, false);
    assert_eq!(p.position, 3.);
    assert!(p.playing);
}

#[test]
#[cfg(feature = "system")]
fn filesystem_video_open_does_not_replace_failed_loads_with_demo() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/movie.avi";
    assert!(matches!(
        VideoApp::new(Some(path), sys.as_mut()).player,
        Err(Error::Open)
    ));
    sys.write_file(path, b"bad").unwrap();
    assert!(matches!(
        VideoApp::new(Some(path), sys.as_mut()).player,
        Err(Error::Format)
    ));
    sys.write_file(path, DEMO).unwrap();
    let app = VideoApp::new(Some(path), sys.as_mut());
    assert!(!app.demo);
    assert_eq!(app.folder, "/home/user");
    assert_eq!(app.player.unwrap().movie.duration(), 4.);
}

#[test]
fn real_window_handles_pause_keyboard_seek_drag_and_hidpi() {
    let mut ui = Ui::new();
    let mut app = VideoApp::new(None, &mut NullSystem);
    let mut settings = Settings::default();
    ui.look.animations = false;
    settings.language = Language::English;
    let mut frame = |app: &mut VideoApp, time, key, mouse, scale| {
        let mut input = FrameInput {
            width: 1280,
            height: 960,
            scale,
            time,
            mouse,
            ..Default::default()
        };
        if let Some(key) = key {
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            });
        }
        if mouse.is_some() {
            input.buttons = MouseButtons(MouseButtons::LEFT);
        }
        ui.begin(&input);
        app.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut NullSystem,
                settings: &mut settings,
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 9,
            },
            Rect::new(0., 0., 520., 410.),
        );
        ui.end();
        let cards = &ui.p.frame().previews;
        assert_eq!(cards.len(), 1);
        assert!(cards[0].card[2] > (384. * scale) as i32);
        assert!(cards[0].stream.is_some());
        cards[0].identity
    };
    let first = frame(&mut app, 1., None, None, 2.);
    assert!(!app.player.as_ref().unwrap().playing);
    frame(&mut app, 2., Some(Key::Space), None, 1.);
    assert!(app.player.as_ref().unwrap().playing);
    let later = frame(&mut app, 3., Some(Key::Right), None, 1.);
    assert_ne!(first, later);
    assert_eq!(app.player.as_ref().unwrap().position, 2.);
    frame(&mut app, 4., Some(Key::End), None, 1.);
    assert_eq!(app.player.as_ref().unwrap().position, 4.);
    frame(&mut app, 5., None, Some(Vec2::new(174., 371.)), 1.);
    assert_eq!(app.player.as_ref().unwrap().position, 1.);
}

#[test]
fn every_quarter_speed_keeps_video_time_in_step_with_the_mixer() {
    let movie = demo();
    let mut clip = Embedded::parse(DEMO.to_vec()).unwrap();
    assert_eq!(clip.rate(), 1.);
    for (i, &rate) in SPEEDS.iter().enumerate() {
        assert_eq!(rate, (i + 1) as f64 / 4.);
        assert!(clip.set_rate(rate));
        assert_eq!(clip.rate(), rate);
        let mut cursor = movie.track(3., rate).unwrap();
        let frames = core::iter::from_fn(|| cursor.next_sample()).count();
        assert_eq!(frames, 192000_usize.div_ceil(i + 1));
    }
    for bad in [0., -0.5, 1.1, 2.25, f64::NAN] {
        assert!(!clip.set_rate(bad));
        assert_eq!(clip.rate(), 2.);
    }
}

#[test]
fn embedded_pcm_advances_without_copying_frames_and_seeks_across_chunks() {
    let movie = demo();
    assert!(movie.has_audio());
    let mut full = movie.track(0., 1.).unwrap();
    let mut late = movie.track(3., 2.).unwrap();
    let mut heard = false;
    for frame in 0..192_000 {
        let [l, r] = full.next_sample().unwrap();
        assert_eq!(l, r);
        heard |= l.abs() > 1000;
        if frame >= 144_000 && frame % 2 == 0 {
            assert_eq!(late.next_sample(), Some([l, r]));
        }
    }
    assert!(heard);
    assert_eq!(full.next_sample(), None);
    assert_eq!(late.next_sample(), None);
    let mut unsupported = DEMO.to_vec();
    let header = offset(&unsupported, b"auds");
    let fmt = header + offset(&unsupported[header..], b"strf") + 8;
    unsupported[fmt] = 3;
    let movie = Movie::parse(Cow::Owned(unsupported)).unwrap();
    assert!(!movie.has_audio());
    assert!(movie.picture(1).is_ok());
}

#[test]
fn stereo_interpolation_crosses_non_contiguous_pcm_blocks() {
    let mut pcm = pcm::Pcm::new(
        *b"01",
        &[1, 0, 2, 0, 192, 93, 0, 0, 0, 119, 1, 0, 4, 0, 16, 0],
    )
    .unwrap();
    let bytes = [0i16, 400, 99, 99, 400, -400]
        .map(i16::to_le_bytes)
        .concat();
    assert!(pcm.push(*b"01wb", 0..4));
    assert!(pcm.push(*b"01wb", 8..12));
    let mut track = AudioTrack::new(Arc::new(pcm), Arc::new(Cow::Owned(bytes)), 0., 1., 1.);
    assert_eq!(track.next_sample(), Some([0, 400]));
    assert_eq!(track.next_sample(), Some([200, 0]));
    assert_eq!(track.next_sample(), Some([400, -400]));
    assert_eq!(track.next_sample(), Some([400, -400]));
    assert_eq!(track.next_sample(), None);
    let mut fixture = AudioTrack::test_track();
    assert_eq!(fixture.next_sample(), Some([1024, 1024]));
}

#[test]
fn ui_sends_audio_only_on_real_playback_transitions() {
    use crate::apps::Request;
    let mut ui = Ui::new();
    let mut app = VideoApp::new(None, &mut NullSystem);
    let mut settings = Settings::default();
    let mut run = |app: &mut VideoApp, pcm: bool, key: Option<Key>| {
        let mut input = FrameInput {
            width: 640,
            height: 480,
            scale: 1.,
            time: ui.now + 0.1,
            ..Default::default()
        };
        if let Some(key) = key {
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            });
        }
        ui.begin(&input);
        ui.route_popup_keyboard();
        let mut requests = Vec::new();
        settings.mixer.pcm = pcm;
        app.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut NullSystem,
                settings: &mut settings,
                stats: &Stats::default(),
                requests: &mut requests,
                focused: true,
                wid: 19,
            },
            Rect::new(0., 0., 520., 410.),
        );
        ui.end();
        requests
    };
    assert!(run(&mut app, false, None).is_empty());
    let started = |requests: Vec<Request>| {
        matches!(
            &requests[..],
            [Request::VideoAudio {
                owner: 19,
                track: Some(_)
            }]
        )
    };
    let paused = |requests: Vec<Request>| {
        matches!(
            &requests[..],
            [Request::VideoAudio {
                owner: 19,
                track: None
            }]
        )
    };
    assert!(started(run(&mut app, true, None)));
    assert!(run(&mut app, true, None).is_empty());
    assert!(started(run(&mut app, true, Some(Key::Right))));
    assert!(started(run(&mut app, true, Some(Key::Up))));
    // Opening the menu and browsing its rows keep the audio binding.
    // Only activating the checkbox replaces it, at the current speed.
    assert!(app.player.as_ref().unwrap().preserve_pitch);
    assert!(run(&mut app, true, Some(Key::Char('s'))).is_empty());
    assert!(run(&mut app, true, Some(Key::End)).is_empty());
    assert!(started(run(&mut app, true, Some(Key::Enter))));
    let player = app.player.as_ref().unwrap();
    assert!(!player.preserve_pitch);
    assert_eq!(SPEEDS[player.speed], 1.25);
    assert!(paused(run(&mut app, true, Some(Key::Space))));
    assert!(run(&mut app, true, None).is_empty());
    assert!(started(run(&mut app, true, Some(Key::Space))));
    assert!(paused(run(&mut app, true, Some(Key::End))));
}

#[cfg(feature = "system")]
#[test]
fn save_frame_never_overwrites_and_opens_the_actual_decoded_file() {
    let mut sys = crate::system::DemoSystem::boxed();
    let mut player = Player::new(demo());
    player.seek(1.5);
    player.decode().unwrap();
    let a = controls::save_frame(sys.as_mut(), &player).unwrap();
    let first = sys.read_file(&a).unwrap();
    assert_eq!(&first[..], player.movie.jpeg(18).unwrap());
    sys.mkdir("/home/user/Изображения/Frame-2.jpg").unwrap();
    player.step(-1);
    let b = controls::save_frame(sys.as_mut(), &player).unwrap();
    assert_eq!(b, "/home/user/Изображения/Frame-3.jpg");
    assert_eq!(sys.read_file(&b).unwrap(), player.movie.jpeg(17).unwrap());
    assert_eq!(sys.read_file(&a).unwrap(), first);
    let sidecar = "/home/user/Изображения/Frame-3.SRT";
    sys.write_file(sidecar, "00:00:00,150 --> 00:00:04,019\n字幕\n".as_bytes())
        .unwrap();
    let track = captions::Track::load("/home/user/Изображения/Frame-3.avi", sys.as_mut()).unwrap();
    assert_eq!(track.at(1.), Some("字幕"));
}

#[test]
fn double_tap_and_sound_sliders_only_change_targeted_controls() {
    use crate::shell::sound::Source;
    let mut ui = Ui::new();
    let mut app = VideoApp::new(None, &mut NullSystem);
    let mut settings = Settings::default();
    settings.mixer.pcm = true;
    ui.look.animations = false;
    let mut input = FrameInput {
        width: 800,
        height: 450,
        time: 1.,
        scale: 1.,
        ..Default::default()
    };
    let mut point =
        |app: &mut VideoApp, ui: &mut Ui, settings: &mut Settings, x: f32, y: f32, down: bool| {
            input.time += 0.05;
            input.mouse = Some(Vec2::new(x, y));
            input.buttons = MouseButtons(if down { MouseButtons::LEFT } else { 0 });
            ui.begin(&input);
            app.ui(
                &mut AppCx {
                    ui,
                    sys: &mut NullSystem,
                    settings,
                    stats: &Stats::default(),
                    requests: &mut Vec::new(),
                    focused: true,
                    wid: 88,
                },
                Rect::new(0., 0., 800., 450.),
            );
            ui.end();
        };
    for down in [false, true, false, true, false] {
        point(&mut app, &mut ui, &mut settings, 310., 140., down);
    }
    assert_eq!(ui.fullscreen, Some(88));
    assert!(!app.player.as_ref().unwrap().playing);
    let before = settings.mixer.levels;
    for down in [true, false] {
        point(&mut app, &mut ui, &mut settings, 204., 373., down);
    }
    let mut expected = before;
    expected[Source::Video as usize] = 50;
    assert_eq!(settings.mixer.levels, expected);
    for down in [true, false] {
        point(&mut app, &mut ui, &mut settings, 134., 373., down);
    }
    expected[Source::Video as usize] |= 128;
    assert_eq!(settings.mixer.levels, expected);
    for down in [true, false] {
        point(&mut app, &mut ui, &mut settings, 134., 373., down);
    }
    expected[Source::Video as usize] &= 127;
    assert_eq!(settings.mixer.levels, expected);
    ui.touch = true;
    ui.fullscreen = None;
    for down in [true, false] {
        point(&mut app, &mut ui, &mut settings, 400., 225., down);
    }
    assert!(
        app.player.as_ref().unwrap().playing,
        "phone play must not toggle twice"
    );
    for down in [true, false, true, false] {
        point(&mut app, &mut ui, &mut settings, 120., 90., down);
    }
    assert!(app.controls.cover);
    assert_eq!(ui.fullscreen, None);
}

#[test]
fn quicktime_track_indexes_original_jpegs_and_rejects_bad_ranges() {
    let bytes = include_bytes!("fixtures/spiral.mov");
    let movie = Movie::parse(Cow::Borrowed(bytes)).unwrap();
    assert_eq!(movie.codec(), "MJPEG");
    assert_eq!(movie.duration(), 0.25);
    let mut quicktime = movie.track(0., 1.).unwrap();
    let mut original = demo().track(0., 1.).unwrap();
    for _ in 0..12_000 {
        assert_eq!(quicktime.next_sample(), original.next_sample());
    }
    assert_eq!(quicktime.next_sample(), None);
    for n in 0..3 {
        assert_eq!(movie.jpeg(n), demo().jpeg(n));
        assert_eq!(movie.at(movie.time(n)), n);
    }
    for (tag, at, replacement) in [
        (b"stco", 12, 4u32), // header, not the mdat payload
        (b"stco", 12, u32::MAX),
        (b"stsz", 12, u32::MAX),
        (b"stsc", 16, u32::MAX),
        (b"stts", 16, 0),
    ] {
        let mut malformed = bytes.to_vec();
        let index = offset(&malformed, tag) + at;
        malformed[index..index + 4].copy_from_slice(&replacement.to_be_bytes());
        assert!(Movie::parse(Cow::Owned(malformed)).is_err(), "{tag:?}");
    }
}

#[test]
fn user_files_with_mov_mp4_or_m4v_open_in_video() {
    use crate::apps::{AppKind, Request};
    for ext in ["mOv", "Mp4", "m4V", "Avi", "wEbM"] {
        let path = alloc::format!("/home/user/my film.{ext}");
        let mut requests = Vec::new();
        crate::apps::explorer::open_document(path.clone(), &mut requests);
        assert_eq!(requests, [Request::Open(AppKind::Video, Some(path))]);
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn aac_lc_priming_interpolation_and_random_seeks_follow_media_time() {
    let input = include_bytes!("fixtures/chart.mp4");
    let mut p = Player::new(Movie::parse(Cow::Borrowed(input)).unwrap());
    assert_eq!(p.movie.audio_description(), " + AAC");
    let Some(pcm::Sound::Aac(track)) = &p.movie.audio else {
        panic!()
    };
    assert_eq!(
        (track.skip, track.silence, track.rate, track.frames),
        (1024, 0, 44100, 89224)
    );
    assert_eq!(track.request(0.), (Some(1), true));
    p.pipeline.sound = true;
    let ready = |p: &mut Player| {
        for _ in 0..24 {
            if !p.service(&mut NullSystem).unwrap() {
                assert!(!p.pipeline.waiting);
                return;
            }
        }
        panic!("decoder did not yield a complete window");
    };
    ready(&mut p);
    let mut track = p.movie.track(0., 1.).unwrap();
    // FFmpeg 7.1 AAC → stereo s16le at 44.1 kHz, sampled on the common
    // 147/160 grid. Compare after interpolation to the 48 kHz mixer.
    let checkpoints: [(usize, i16); 7] = [
        (14080, -1613),
        (30080, -2283),
        (57120, -495),
        (73120, 2609),
        (78400, -1890),
        (87200, 683),
        (90080, -370),
    ];
    for i in 0..96_000 {
        if i % 2400 == 0 {
            p.position = i as f64 / 48_000.;
            ready(&mut p);
        }
        let sample = track.next_sample().unwrap();
        if let Some((_, expected)) = checkpoints.iter().find(|(at, _)| *at == i) {
            for ch in sample {
                assert!(ch.abs_diff(*expected) < 96, "{i}: {ch} vs {expected}");
            }
        }
    }
    assert_eq!(track.next_sample(), None);
    let mut p = Player::new(Movie::parse(Cow::Borrowed(input)).unwrap());
    p.pipeline.sound = true;
    for (i, expected) in checkpoints.iter().rev() {
        p.seek(*i as f64 / 48000.);
        ready(&mut p);
        let pair = p
            .movie
            .track(p.position, 1.)
            .unwrap()
            .next_sample()
            .unwrap();
        assert!(pair[0].abs_diff(*expected) < 110, "seek {i}: {pair:?}");
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn one_invalid_es_descriptor_does_not_hide_independent_video() {
    let mut data = include_bytes!("fixtures/chart.mp4").to_vec();
    let start = offset(&data, b"esds");
    data[start + 8..start + 15].fill(255);
    let m = Movie::parse(Cow::Owned(data)).unwrap();
    assert!(!m.has_audio());
    assert_eq!(m.frames.len(), 12);
}

struct TouchPlayer {
    app: VideoApp,
    settings: Settings,
    input: FrameInput,
    ui: Ui,
}

impl TouchPlayer {
    fn new() -> Self {
        let mut ui = Ui::new();
        ui.look.animations = false;
        ui.touch = true;
        let mut settings = Settings::default();
        settings.mixer.pcm = true;
        let mut player = Self {
            app: VideoApp::new(None, &mut NullSystem),
            ui,
            input: FrameInput {
                width: 360,
                height: 800,
                time: 4.,
                scale: 1.,
                ..Default::default()
            },
            settings,
        };
        player.point(4., 4., false);
        player
    }

    fn point(&mut self, x: f32, y: f32, down: bool) -> Vec<crate::apps::Request> {
        self.input.time += 0.05;
        self.input.mouse = Some(Vec2::new(x, y));
        self.input.buttons = MouseButtons(if down { MouseButtons::LEFT } else { 0 });
        self.ui.begin(&self.input);
        let body = self.ui.screen();
        let mut requests = Vec::new();
        self.app.ui(
            &mut AppCx {
                ui: &mut self.ui,
                settings: &mut self.settings,
                sys: &mut NullSystem,
                stats: &Stats::default(),
                focused: true,
                requests: &mut requests,
                wid: 12,
            },
            body,
        );
        self.ui.end();
        requests
    }

    fn position(&self) -> f64 {
        self.app.player.as_ref().unwrap().position
    }
}

#[test]
fn horizontal_drag_has_fine_control_and_does_not_trigger_a_tap() {
    let mut v = TouchPlayer::new();
    assert_eq!(v.position(), 0.);
    v.point(15., 415., true);
    v.point(105., 415., true);
    assert!(v.app.controls.scrub.active);
    assert_eq!(v.position(), 1.);
    v.point(105., 300., true);
    assert_eq!(v.position(), 1.);
    v.point(195., 300., true);
    assert_eq!(v.position(), 1.25);
    v.point(285., 220., true);
    assert!((v.position() - 1.35).abs() < 0.0001);
    v.point(285., 220., false);
    assert!(!v.app.controls.scrub.active);
    assert!(v.app.controls.scrub.ignore_tap);
    assert!(!v.app.player.as_ref().unwrap().playing);
    v.point(180., 400., true);
    v.point(180., 400., false);
    assert!(v.app.player.as_ref().unwrap().playing);
}

#[test]
fn audio_is_quiet_during_a_scrub_and_restarts_only_on_release() {
    use crate::apps::Request;
    let mut v = TouchPlayer::new();
    v.point(180., 400., true);
    v.point(180., 400., false);
    v.point(30., 200., true);
    let moved = v.point(180., 200., true);
    assert!(matches!(
        moved.as_slice(),
        [Request::VideoAudio {
            owner: 12,
            track: None
        }]
    ));
    let position = v.position();
    let revision = v.app.player.as_ref().unwrap().revision;
    assert!(v.point(180., 200., true).is_empty());
    assert_eq!(v.position(), position);
    assert_eq!(v.app.player.as_ref().unwrap().revision, revision);
    let end = v.point(180., 200., false);
    assert!(matches!(
        end.as_slice(),
        [Request::VideoAudio {
            owner: 12,
            track: Some(_)
        }]
    ));
    assert!(v.app.player.as_ref().unwrap().playing);
    v.point(180., 200., false);
    assert!(v.position() > position);
    v.point(40., 42., true);
    let open = v.point(40., 42., false);
    assert!(matches!(
        open.as_slice(),
        [
            Request::Open(crate::apps::AppKind::Photos, None),
            Request::VideoAudio {
                owner: 12,
                track: None
            }
        ]
    ));
    assert!(!v.app.player.as_ref().unwrap().playing);
}

#[test]
fn moving_past_the_track_then_back_does_not_lose_play_state() {
    let mut v = TouchPlayer::new();
    let bar = controls::Bar::layout(v.ui.views.video, v.ui.screen(), true);
    let center = bar.track.center();
    v.point(180., 400., true);
    v.point(180., 400., false);
    v.point(center.x, center.y, true);
    assert_eq!(v.position(), 2.);
    v.point(356., center.y, true);
    assert_eq!(v.position(), 4.);
    v.point(250., center.y, true);
    let expected = (250. - bar.track.x) / bar.track.w * 4.;
    assert!((v.position() - f64::from(expected)).abs() < 0.001);
    v.point(250., center.y, false);
    assert!(v.app.player.as_ref().unwrap().playing);
}

#[test]
fn paused_phone_recording_keeps_the_same_surface_but_a_film_never_tints_the_edges() {
    let mut ui = Ui::new();
    ui.look.animations = false;
    let mut app = VideoApp::new(None, &mut NullSystem);
    let mut settings = Settings::default();
    app.demo = false;
    let mut draw = |app: &mut VideoApp, time| {
        ui.begin(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time,
            ..Default::default()
        });
        app.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut NullSystem,
                settings: &mut settings,
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 8,
            },
            Rect::new(0., 50., 480., 940.),
        );
        ui.end();
        app.phone_colors()
    };
    assert_eq!(draw(&mut app, 0.), None);
    app.player = Ok(Player::new(
        Movie::parse(Cow::Borrowed(include_bytes!("fixtures/spiral.wav"))).unwrap(),
    ));
    let before = draw(&mut app, 1.).expect("audio gradient");
    app.toggle_playback();
    assert_eq!(draw(&mut app, 3.), Some(before));
    assert!(!app.player.as_ref().unwrap().playing);
    app.suspend(true);
    assert_eq!(app.phone_colors(), None);
    app.player = Ok(Player::new(demo()));
    assert_eq!(draw(&mut app, 5.), None);
}

#[cfg(feature = "system")]
#[test]
fn local_webvtt_menu_switches_tracks_and_appearance_without_seeking() {
    for (touch, language) in [(true, Language::Russian), (false, Language::English)] {
        let mut sys = crate::system::DemoSystem::boxed();
        sys.write_file("/home/user/film.avi", DEMO).unwrap();
        sys.write_file(
            "/home/user/film.en.vtt",
            b"WEBVTT\n\n00:00.000 --> 00:04.000\nShore",
        )
        .unwrap();
        sys.write_file(
            "/home/user/film.ru.vtt",
            "WEBVTT\n\n00:00.000 --> 00:04.000\nБерег".as_bytes(),
        )
        .unwrap();
        sys.write_file(
            "/home/user/film.srt",
            b"1\n00:00:00,000 --> 00:00:04,000\nWater",
        )
        .unwrap();
        let mut app = VideoApp::new(Some("/home/user/film.avi"), sys.as_mut());
        let mut ui = Ui::new();
        ui.look.animations = false;
        ui.touch = touch;
        let mut settings = Settings::default();
        settings.language = language;
        let mut time = 0.;
        let mut frame = |app: &mut VideoApp, ui: &mut Ui, key: Key, shift: bool| {
            time += 0.04;
            let mut input = FrameInput {
                width: 480,
                height: 640,
                time,
                scale: 1.,
                ..Default::default()
            };
            input.mods.shift = shift;
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: input.mods,
            });
            input.keys.push(KeyEvent {
                key,
                down: false,
                mods: input.mods,
            });
            ui.begin(&input);
            ui.route_popup_keyboard();
            app.ui(
                &mut AppCx {
                    ui,
                    sys: sys.as_mut(),
                    settings: &mut settings,
                    stats: &Stats::default(),
                    requests: &mut Vec::new(),
                    focused: true,
                    wid: 1,
                },
                Rect::new(0., 0., 480., 640.),
            );
            ui.end();
        };
        frame(&mut app, &mut ui, Key::Space, false);
        assert!(!app.player.as_ref().unwrap().playing);
        let idx = if touch { 2 } else { 1 };
        assert_eq!(app.subtitles.selected(), Some(idx));
        frame(&mut app, &mut ui, Key::Char('c'), true);
        let entries = &ui.popup.as_ref().unwrap().items;
        assert!(entries[idx + 1].checked);
        assert!(entries[1].label.ends_with("SRT"));
        for _ in 0..idx {
            frame(&mut app, &mut ui, Key::Up, false);
        }
        frame(&mut app, &mut ui, Key::Enter, false);
        assert_eq!(app.subtitles.selected(), Some(0));
        assert_eq!(app.subtitles.track().unwrap().at(0.), Some("Water"));
        frame(&mut app, &mut ui, Key::Char('c'), false);
        assert!(app.controls.captions_hidden);
        frame(&mut app, &mut ui, Key::Char('c'), false);
        assert!(!app.controls.captions_hidden);
        frame(&mut app, &mut ui, Key::Char('c'), true);
        for _ in 0..4 {
            frame(&mut app, &mut ui, Key::Down, false);
        }
        frame(&mut app, &mut ui, Key::Enter, false);
        assert_eq!(app.subtitles.style, SubtitleStyle::Large);
        assert_eq!(app.player.as_ref().unwrap().position, 0.);
    }
}
