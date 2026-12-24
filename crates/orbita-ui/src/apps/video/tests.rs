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
    p.speed = 4;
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
