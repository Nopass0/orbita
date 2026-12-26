use super::*;
use crate::{FrameInput, apps::Request, system::DemoSystem};

const SONG: &str = "/home/user/01.wav";
const NEXT: &str = "/home/user/02.wav";
const MOVIE: &str = "/home/user/palette.mov";
const ROWS: &str = "orbita:photos/audio";

fn scene(phone: bool, arg: Option<&str>) -> (Desktop, u64, FrameInput) {
    let mut d = Desktop::new(DemoSystem::boxed());
    if phone {
        d.enable_phone();
    }
    d.settings.mixer.pcm = true;
    d.settings.sounds = false;
    d.settings.look.animations = false;
    for path in [SONG, NEXT] {
        d.sys
            .write_file(
                path,
                include_bytes!("../../../apps/video/fixtures/spiral.wav"),
            )
            .unwrap();
    }
    d.sys
        .write_file(
            MOVIE,
            include_bytes!("../../../apps/video/fixtures/spiral.mov"),
        )
        .unwrap();
    let owner = d.open(AppKind::Photos, arg);
    let mut input = FrameInput {
        width: if phone { 480 } else { 1280 },
        height: if phone { 1040 } else { 800 },
        scale: 1.,
        time: 1.,
        ..Default::default()
    };
    for _ in 0..16 {
        tick(&mut d, &mut input);
    }
    (d, owner, input)
}

fn tick(d: &mut Desktop, input: &mut FrameInput) {
    input.time += 0.01;
    d.frame_without_cursor(input);
}

fn select(d: &mut Desktop, input: &mut FrameInput, path: &str) {
    d.requests
        .push(Request::Open(AppKind::Video, Some(path.into())));
    tick(d, input);
    tick(d, input);
}

#[test]
fn album_movie_and_return_keep_one_window_and_the_original_folder() {
    for phone in [true, false] {
        let (mut d, id, mut f) = scene(phone, Some("/home/user"));
        assert!(d.windows[0].app.photos().unwrap().contains_media(MOVIE));
        select(&mut d, &mut f, MOVIE);
        assert_eq!(d.windows.len(), 1);
        assert_eq!(d.focused, Some(id));
        let app = &d.windows[0].app;
        assert_eq!(app.kind(), AppKind::Photos);
        assert!(app.player_visible());
        assert_eq!(app.title(), "palette.mov");
        assert_eq!(d.open(AppKind::Photos, None), id);
        tick(&mut d, &mut f);
        let app = &d.windows[0].app;
        assert!(!app.player_visible());
        assert!(app.photos().unwrap().in_library());
        assert_eq!(app.session_arg().as_deref(), Some("/home/user"));
        assert!(d.audio.video.is_empty());
    }
}

#[test]
fn recording_plays_beneath_its_album_without_another_player_or_a_seek() {
    for phone in [true, false] {
        let (mut d, id, mut f) = scene(phone, Some(ROWS));
        select(&mut d, &mut f, SONG);
        let first = d.audio.video[0].clone();
        assert_eq!(first.0, win_key(id, 0));
        assert_eq!(d.windows.len(), 1);
        assert_eq!(d.open(AppKind::Photos, Some(ROWS)), id);
        tick(&mut d, &mut f);
        assert_eq!(d.audio.video[0], first);
        assert_eq!(d.recording_order(id, SONG), [SONG, NEXT]);
        let App::Video(v) = &d.windows[0].app else {
            panic!("transport missing")
        };
        assert!(v.playback().is_some_and(|p| p.playing && p.queued));
        assert!(d.windows[0].app.photos().is_some());
        select(&mut d, &mut f, SONG);
        assert_eq!(d.windows.len(), 1);
        assert_eq!(d.audio.video[0], first);
        assert!(d.windows[0].app.player_visible());
        assert_eq!(d.open(AppKind::Photos, None), id);
        d.play_recording(win_key(id, 0), NEXT);
        tick(&mut d, &mut f);
        assert_eq!(d.library_player(NEXT), Some(id));
        assert!(d.windows[0].app.photos().is_some());
        assert_eq!(d.windows.len(), 1);
        d.close(id);
        assert!(d.audio.video.is_empty());
    }
}

#[test]
fn opening_an_audition_adopts_its_cursor_and_rejects_out_of_scope_files() {
    let (mut d, id, mut f) = scene(true, Some(ROWS));
    assert_eq!(d.present_library_file("/home/user/missing.wav"), None);
    assert_eq!(d.present_library_file(MOVIE), None);
    d.play_recording(win_key(id, 0), SONG);
    tick(&mut d, &mut f);
    let initial = d.audio.video[0].clone();
    assert_eq!(
        d.windows.len(),
        2,
        "the old private preview was not created"
    );
    select(&mut d, &mut f, SONG);
    assert_eq!(d.library_player(SONG), Some(id));
    assert_eq!(d.focused, Some(id));
    assert_eq!(d.windows.len(), 1);
    assert_eq!(d.audio.video.len(), 1);
    assert_eq!(d.audio.video[0].1, initial.1);
    assert_eq!(d.audio.video[0].0, win_key(id, 0));
}
