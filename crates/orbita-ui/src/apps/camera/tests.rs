use super::*;
use crate::{
    Vec2,
    apps::Request,
    gfx::bitmap::BitmapWallpaper,
    input::{FrameInput, Key, KeyEvent, Modifiers, MouseButtons},
    shell::{Settings, Stats},
    system::ShellPort,
    ui::Ui,
};

fn jpeg() -> Vec<u8> {
    let avi = include_bytes!("../video/spiral.avi");
    let at = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
    let len = u32::from_le_bytes(avi[at + 4..at + 8].try_into().unwrap()) as usize;
    avi[at + 8..at + 8 + len].to_vec()
}

struct View {
    camera: Camera,
    sys: ShellPort,
    settings: Settings,
    ui: Ui,
    input: FrameInput,
    requests: Vec<Request>,
}

impl View {
    fn new(phone: bool) -> Self {
        let mut sys = ShellPort::demo("VM", "CPU");
        assert!(sys.set_camera_input(Some(jpeg())));
        let mut ui = Ui::new();
        ui.touch = phone;
        ui.look.animations = false;
        let mut view = Self {
            camera: Camera::default(),
            sys,
            settings: Settings::default(),
            ui,
            input: FrameInput {
                width: if phone { 320 } else { 832 },
                height: if phone { 650 } else { 568 },
                time: 2.,
                scale: 1.,
                ..Default::default()
            },
            requests: Vec::new(),
        };
        view.draw(0.05, true);
        view
    }
    fn draw(&mut self, delta: f64, focused: bool) -> Option<Exit> {
        self.input.time += delta;
        self.ui.begin(&self.input);
        let rect = self.ui.screen();
        let result = self.camera.ui(
            &mut AppCx {
                sys: &mut self.sys,
                ui: &mut self.ui,
                settings: &mut self.settings,
                stats: &Stats::default(),
                requests: &mut self.requests,
                focused,
                wid: 173,
            },
            rect,
        );
        self.ui.end();
        self.input.keys.clear();
        result
    }
    fn press(&mut self, key: Key) -> Option<Exit> {
        self.input.keys.push(KeyEvent {
            key,
            mods: Modifiers::default(),
            down: true,
        });
        self.draw(0.10, true)
    }
    fn tap(&mut self, x: f32, y: f32) -> Option<Exit> {
        self.input.mouse = Some(Vec2::new(x, y));
        self.input.buttons = MouseButtons(MouseButtons::LEFT);
        self.draw(0.04, true);
        self.input.buttons = MouseButtons(0);
        self.draw(0.04, true)
    }
    fn recent_path(&self) -> String {
        self.camera.recent.as_ref().unwrap().0.clone()
    }
}

#[test]
fn keyboard_and_touch_capture_the_displayed_jpeg_without_overwriting() {
    for phone in [true, false] {
        let mut v = View::new(phone);
        assert!(v.camera.ready());
        let old = "/home/user/Изображения/IMG-1.jpg";
        v.sys.mkdir("/home/user/Изображения").ok();
        v.sys.write_file(old, b"existing").unwrap();
        if phone {
            v.tap(160., 597.);
        } else {
            v.press(Key::Space);
        }
        assert_eq!(v.sys.read_file(old).unwrap(), b"existing");
        let path = v.recent_path();
        assert_eq!(path, "/home/user/Изображения/IMG-2.jpg");
        assert_eq!(v.sys.read_file(&path).unwrap(), jpeg());
        assert!(matches!(v.press(Key::Char('o')), Some(Exit::Photo(p)) if p==path));
    }
}

#[test]
fn zoom_and_mirror_export_the_same_bitmap_even_when_sensor_disappears() {
    let mut v = View::new(false);
    v.press(Key::Char('z'));
    v.press(Key::Char('m'));
    v.draw(0.1, true);
    let live = &v.camera.current.as_ref().unwrap().bitmap.1;
    assert_eq!(live.dimensions(), (96, 54));
    let expected = live.encode_png().unwrap();
    v.press(Key::Enter);
    assert!(v.camera.saving());
    v.sys.set_camera_input(None);
    v.draw(0.1, false);
    let path = v.recent_path();
    assert!(path.ends_with(".png"));
    let bytes = v.sys.read_file(&path).unwrap();
    assert_eq!(
        BitmapWallpaper::decode_png(&bytes).unwrap().dimensions(),
        (96, 54)
    );
    assert_eq!(bytes, expected);
    assert!(!v.camera.saving());
}

#[test]
fn no_fabricated_source_and_no_shutter_after_disconnect() {
    let mut v = View::new(true);
    v.sys.set_camera_input(None);
    v.draw(0.2, true);
    assert_eq!(v.camera.state, State::Offline);
    assert!(v.camera.current.is_none());
    v.press(Key::Space);
    assert!(v.camera.recent.is_none());
    v.sys.set_camera_input(Some(b"bad".to_vec()));
    v.draw(1.1, true);
    assert_eq!(v.camera.state, State::Invalid);
    v.sys.set_camera_input(Some(jpeg()));
    v.draw(1.1, true);
    assert!(v.camera.ready());
}

#[test]
fn timer_cancels_on_hide_and_only_fires_on_explicit_restart() {
    let mut v = View::new(true);
    v.press(Key::Char('t'));
    v.press(Key::Space);
    assert!(v.camera.deadline.is_some());
    v.draw(1., false);
    assert_eq!(v.camera.deadline, None);
    v.draw(4., true);
    assert!(v.camera.recent.is_none());
    v.press(Key::Space);
    v.draw(2.9, true);
    assert!(v.camera.recent.is_none());
    v.draw(0.2, true);
    assert_eq!(v.sys.read_file(&v.recent_path()).unwrap(), jpeg());
    v.press(Key::Space);
    assert!(v.press(Key::Escape).is_none());
    assert_eq!(v.camera.deadline, None);
    assert!(matches!(v.press(Key::Escape), Some(Exit::Album)));
}

#[test]
fn memory_and_transform_limits_are_applied_before_decoding() {
    let mut sys = ShellPort::demo("VM", "CPU");
    assert!(!sys.set_camera_input(Some(alloc::vec![0;orbita_mobile::camera::FRAME_LIMIT+1])));
    assert!(matches!(sys.camera_frame(1), Capture::Offline));
    for zoom in [0, 3, 255] {
        let task = Task::Exposure {
            data: Arc::new(jpeg()),
            zoom,
            anchor: None,
            mirror: false,
            framing: Framing::Sensor,
        };
        assert!(matches!(sys.photo(task), ThumbnailRequest::Ready(None)));
    }
}

#[test]
fn a_video_tap_saves_original_frames_and_returns_to_the_photo_crop() {
    for phone in [false, true] {
        let mut v = View::new(phone);
        v.press(Key::Char('m'));
        v.press(Key::Char('z'));
        if phone {
            v.tap(204., 534.);
        } else {
            v.press(Key::Char('v'));
        }
        v.draw(0.1, true);
        assert!(v.camera.video && v.camera.ready());
        let start = v.camera.current.as_ref().unwrap();
        assert_eq!(start.bitmap.1.dimensions(), (192, 108));
        assert!(!start.mirror);
        v.sys.mkdir("/home/user/Видео").ok();
        let old = "/home/user/Видео/VID-1.avi";
        v.sys.write_file(old, b"existing").unwrap();
        if phone {
            v.tap(160., 597.);
        } else {
            v.press(Key::Space);
        }
        assert!(v.camera.recording());
        v.draw(1.1, true);
        v.press(Key::Char('v'));
        v.press(Key::Char('m'));
        assert!(v.camera.video && !v.camera.mirror());
        if phone {
            v.tap(160., 597.);
        } else {
            v.press(Key::Space);
        }
        assert!(!v.camera.recording() && !v.camera.saving());
        assert_eq!(v.sys.read_file(old).unwrap(), b"existing");
        let path = v.recent_path();
        assert_eq!(path, "/home/user/Видео/VID-2.avi");
        let data = v.sys.read_file(&path).unwrap();
        let image = jpeg();
        assert_eq!(&data[232..232 + image.len()], &image);
        let clip = crate::apps::video::Embedded::parse(data).unwrap();
        assert_eq!(clip.size(), (192, 108));
        assert!((1.3..1.5).contains(&clip.duration()));
        v.press(Key::Char('v'));
        v.draw(0.1, true);
        let restored = v.camera.current.as_ref().unwrap();
        assert!(restored.mirror && restored.zoom == 2);
        assert!(matches!(v.press(Key::Char('o')), Some(Exit::Movie(saved)) if saved==path));
    }
}

#[test]
fn disconnect_focus_loss_and_timeout_stop_and_seal_video_once() {
    for cause in [0, 1, 2] {
        let mut v = View::new(true);
        v.press(Key::Char('v'));
        v.press(Key::Space);
        v.draw(1., true);
        match cause {
            0 => {
                v.sys.set_camera_input(None);
                v.draw(0.2, true);
            }
            1 => {
                v.draw(0.3, false);
            }
            _ => {
                v.draw(120., true);
            }
        }
        assert!(!v.camera.recording());
        v.draw(60., false);
        let path = v.recent_path();
        assert_eq!(path, "/home/user/Видео/VID-1.avi");
        let data = v.sys.read_file(&path).unwrap();
        let m = crate::apps::video::Embedded::parse(data).unwrap();
        if cause == 2 {
            assert_eq!(m.duration(), 60.);
        } else {
            assert!((1.0..1.15).contains(&m.duration()));
        }
        assert_eq!(
            data_size(&v.sys.read_file(&path).unwrap()),
            if cause == 2 { 900 } else { 16 }
        );
        v.draw(1., true);
        assert!(!v.camera.recording() && !v.camera.saving());
        assert_eq!(v.recent_path(), path);
    }
}

fn data_size(avi: &[u8]) -> usize {
    let le = |at| u32::from_le_bytes(avi[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(le(4), avi.len() - 8);
    let index = 220 + le(216);
    assert_eq!(&avi[index..index + 4], b"idx1");
    let frames = le(48);
    assert_eq!(frames, le(140));
    assert_eq!(frames * 16, le(index + 4));
    assert_eq!(index + 8 + frames * 16, avi.len());
    let mut cursor = 224;
    for i in 0..frames {
        let entry = index + 8 + i * 16;
        assert_eq!(&avi[entry..entry + 4], b"00dc");
        assert_eq!(le(entry + 8) + 220, cursor);
        let size = le(cursor + 4);
        assert_eq!(size, le(entry + 12));
        assert_eq!(le(entry + 4), if size == 0 { 0 } else { 16 });
        cursor += 8 + size + (size & 1);
    }
    assert_eq!(cursor, index);
    frames
}

#[test]
fn odd_chunks_hold_frames_and_size_cap_allow_a_complete_index() {
    let mut v = View::new(true);
    let frame = v.camera.current.as_mut().unwrap();
    let mut clip = Recording::new(2., 1. / 10., 30, frame).unwrap();
    frame.jpeg = Arc::new(alloc::vec![0xff, 0xd8, 0, 0xff, 0xd9]);
    clip.tick(2.32, frame);
    assert!(!clip.stopped);
    for i in 0..17 {
        let mut bytes = alloc::vec![i; orbita_mobile::camera::FRAME_LIMIT];
        bytes[..2].copy_from_slice(&[0xff, 0xd8]);
        frame.jpeg = Arc::new(bytes);
        clip.tick(2.42 + f64::from(i) * 0.1, frame);
    }
    assert!(clip.stopped);
    let (_, data) = clip.finish();
    assert!(data.len() <= 8 * 1024 * 1024);
    assert_eq!(data_size(&data), 19);
}

#[test]
fn camera_swipes_and_double_taps_respect_mode_and_vertical_drags() {
    let mut v = View::new(true);
    let swipe = |v: &mut View, from: Vec2, to: Vec2| {
        v.input.mouse = Some(from);
        v.input.buttons = MouseButtons(MouseButtons::LEFT);
        v.draw(0.08, true);
        v.input.mouse = Some(to);
        v.draw(0.10, true);
        v.input.buttons = MouseButtons(0);
        v.draw(0.10, true);
    };
    v.tap(160., 280.);
    v.tap(160., 280.);
    assert!(v.camera.zoomed);
    swipe(&mut v, Vec2::new(250., 310.), Vec2::new(206., 128.));
    assert!(!v.camera.video);
    swipe(&mut v, Vec2::new(255., 216.), Vec2::new(52., 219.));
    assert!(v.camera.video);
    v.draw(0.1, true);
    assert_eq!(v.camera.current.as_ref().unwrap().zoom, 1);
    v.press(Key::Space);
    swipe(&mut v, Vec2::new(80., 216.), Vec2::new(253., 215.));
    assert!(v.camera.recording() && v.camera.video);
    v.press(Key::Space);
    swipe(&mut v, Vec2::new(67., 211.), Vec2::new(241., 219.));
    assert!(!v.camera.video && v.camera.zoomed);
}

#[test]
fn live_frame_uses_one_scalable_texture_slot_with_rounded_clip() {
    let mut v = View::new(true);
    let current = |view: &View| {
        let mut images = view
            .ui
            .p
            .frame()
            .previews
            .iter()
            .filter(|f| f.stream.is_some());
        let image = images.next().unwrap();
        assert_eq!(image.radius, 0);
        assert!(view.ui.p.frame().instances[image.position].extra[0] > 0.);
        assert!(images.next().is_none());
        (image.stream, image.identity)
    };
    let first = current(&v);
    v.press(Key::Char('m'));
    v.draw(0.1, true);
    let second = current(&v);
    assert_eq!(first.0, second.0);
    assert_ne!(first.1, second.1);
}

#[test]
fn changing_image_leaves_letterbox_and_buttons_outside_damage() {
    let mut v = View::new(true);
    let mut renderer = crate::gfx::soft::SoftRenderer::new(320, 650);
    let damage = |r: &mut crate::gfx::soft::SoftRenderer, v: &View| {
        r.plan(v.ui.p.frame(), &v.ui.p.fonts.atlas, |_| {})
    };
    let _ = damage(&mut renderer, &v);
    v.draw(0.2, true);
    let _ = damage(&mut renderer, &v);
    let first = v.camera.current.as_ref().unwrap().bitmap.0;
    let avi = include_bytes!("../video/spiral.avi");
    let mut at = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
    let mut n = 0;
    while at + 8 < avi.len() {
        let bytes = u32::from_le_bytes(avi[at + 4..at + 8].try_into().unwrap()) as usize;
        if &avi[at..at + 4] == b"00dc" {
            n += 1;
            if n == 12 {
                assert!(
                    v.sys
                        .set_camera_input(Some(avi[at + 8..at + 8 + bytes].to_vec()))
                );
                break;
            }
        }
        at += 8 + bytes + (bytes & 1);
    }
    v.draw(0.20, true);
    assert_ne!(first, v.camera.current.as_ref().unwrap().bitmap.0);
    let rects = damage(&mut renderer, &v);
    assert_eq!(rects.len(), 1);
    assert!(
        rects[0].w >= 285. && rects[0].w < 309. && rects[0].h < 182.,
        "{rects:?}"
    );
    v.draw(0.2, true);
    assert!(damage(&mut renderer, &v).is_empty());
}

#[test]
fn jpeg_arriving_in_a_previously_held_tick_replaces_only_the_hold() {
    let mut v = View::new(true);
    let frame = v.camera.current.as_mut().unwrap();
    let mut clip = Recording::new(2., 0.1, 60, frame).unwrap();
    clip.tick(2.101, frame);
    let first = frame.jpeg.clone();
    frame.jpeg = Arc::new(alloc::vec![0xff, 0xd8, 0, 0xff, 0xd9]);
    clip.tick(2.14, frame);
    clip.tick(2.15, frame);
    let (_, bytes) = clip.finish();
    assert_eq!(data_size(&bytes), 2);
    assert_eq!(&bytes[232..232 + first.len()], &first[..]);
    let next = 232 + first.len() + (first.len() & 1);
    assert_eq!(&bytes[next + 8..next + 13], &frame.jpeg[..]);
}

#[test]
fn exif_camera_orientation_survives_record_and_library_poster() {
    let original = jpeg();
    let mut v = View::new(true);
    v.press(Key::Char('v'));
    for orientation in 1..=8 {
        let tags = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0";
        let mut source = b"\xff\xd8\xff\xe1".to_vec();
        source.extend_from_slice(&((tags.len() + 10) as u16).to_be_bytes());
        source.extend_from_slice(tags);
        source.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
        source.extend_from_slice(&original[2..]);
        assert!(v.sys.set_camera_input(Some(source.clone())));
        v.draw(0.2, true);
        v.press(Key::Space);
        let live = &v.camera.current.as_ref().unwrap().bitmap.1;
        let dimensions = if orientation >= 5 {
            (108, 192)
        } else {
            (192, 108)
        };
        assert_eq!(live.dimensions(), dimensions);
        let visible = live.encode_png().unwrap();
        v.draw(0.5, true);
        v.press(Key::Space);
        let data = v.sys.read_file(&v.recent_path()).unwrap();
        assert_eq!(&data[232..232 + source.len()], &source[..]);
        let player = crate::apps::video::Embedded::parse(data.clone()).unwrap();
        assert_eq!(player.size(), dimensions);
        let ((_, poster), _) = crate::apps::video::poster(data).unwrap();
        assert_eq!(poster.dimensions(), dimensions);
        assert_eq!(poster.encode_png().unwrap(), visible, "EXIF {orientation}");
    }
}

#[test]
fn double_tap_reframes_around_the_displayed_point_and_button_resets_to_center() {
    for mirror in [true, false] {
        let mut v = View::new(true);
        if mirror {
            v.press(Key::Char('m'));
            v.draw(0.1, true);
        }
        v.ui.look.animations = true;
        v.tap(44., 244.);
        v.tap(44., 244.);
        v.draw(0.1, true);
        let frame = v.camera.current.as_ref().unwrap();
        let [ax, _] = frame.anchor.unwrap();
        assert_eq!(frame.zoom, 2);
        assert!(if mirror { ax > 56000 } else { ax < 10000 });
        assert!(v.camera.reticle.is_some());
        let crop = frame.bitmap.1.encode_png().unwrap();
        v.draw(0.5, true);
        assert!(v.camera.reticle.is_none());
        v.press(Key::Space);
        v.draw(0.1, true);
        assert_eq!(v.sys.read_file(&v.recent_path()).unwrap(), crop);
        v.press(Key::Char('z'));
        v.draw(0.1, true);
        v.press(Key::Char('z'));
        v.draw(0.1, true);
        let centered = v.camera.current.as_ref().unwrap();
        assert_eq!(centered.anchor, None);
        assert_ne!(centered.bitmap.1.encode_png().unwrap(), crop);
    }
}

#[test]
fn landscape_capture_modes_and_mirrored_handedness_share_the_same_result() {
    for left in [false, true] {
        let mut v = View::new(true);
        v.input.width = 1040;
        v.input.height = 378;
        v.ui.views.photos.camera.landscape = usize::from(left);
        v.draw(0.1, true);
        let x = if left { 61. } else { 979. };
        v.tap(x, 189.);
        let path = v.recent_path();
        assert_eq!(v.sys.read_file(&path).unwrap(), jpeg());
        v.tap(664., 334.);
        assert!(v.camera.video);
        v.tap(562., 334.);
        assert!(!v.camera.video);
        let preview = &v.ui.p.frame().previews[0];
        assert!(preview.card[2] > 600 && preview.card[3] > 336);
        let expanded = preview.card;
        v.ui.views.photos.camera.overlay = false;
        v.draw(0.1, true);
        let preview = &v.ui.p.frame().previews[0];
        assert!(preview.card[2] > 500 && preview.card[3] > 270);
        assert!(preview.card[2] < expanded[2] && preview.card[3] < expanded[3]);
    }
}

#[test]
fn screen_archive_holds_ticks_and_replays_with_the_same_movie_reader() {
    use super::recording::MjpegArchive;
    let shot = jpeg();
    let mut archive = MjpegArchive::new(17., 1. / 15., 60, (192, 108), &shot).unwrap();
    assert_eq!(archive.frames(), 1);
    archive.hold(17.3);
    assert_eq!(archive.frames(), 5);
    archive.hold(17.2);
    assert_eq!(archive.frames(), 5);
    archive.tick(18., (192, 108), &shot);
    assert_eq!(archive.frames(), 16);
    assert_eq!(archive.seconds(), 1);
    assert!(archive.fill() > 0. && archive.fill() < 0.1);
    assert!(!archive.stopped());
    let data = archive.finish();
    assert_eq!(data_size(&data), 16);
    // One encoded sample, then fifteen empty chunks and a compact index.
    assert_eq!(
        data.len(),
        224 + 16 * (8 + 16) + 8 + shot.len() + (shot.len() & 1)
    );
    let mut player = crate::apps::video::Embedded::parse(data).unwrap();
    assert_eq!(player.size(), (192, 108));
    assert!(!player.has_audio());
    assert!((player.duration() - 16. / 15.).abs() < 0.001);
    let mut ui = Ui::new();
    ui.begin(&FrameInput {
        width: 320,
        height: 180,
        scale: 1.,
        ..Default::default()
    });
    let rect = ui.screen();
    assert!(player.draw(&mut ui, 47, rect));
    ui.end();
}

#[test]
fn screen_archive_limits_complete_an_old_recording_on_resolution_change() {
    use super::recording::MjpegArchive;
    let shot = jpeg();
    for size in [(0, 108), (usize::MAX, 1), (1440, 1600), (1920, 1081)] {
        assert!(MjpegArchive::new(0., 0.1, 4, size, &shot).is_none());
    }
    let size = (192, 108);
    assert!(MjpegArchive::new(f64::NAN, 0.1, 5, size, &shot).is_none());
    assert!(MjpegArchive::new(2., 0., 5, size, &shot).is_none());
    assert!(MjpegArchive::new(2., 0.2, 5, size, b"").is_none());
    let mut too_big = alloc::vec![0xff;1024*1024+1];
    too_big[1] = 0xd8;
    assert!(MjpegArchive::new(2., 0.2, 5, size, &too_big).is_none());
    let mut a = MjpegArchive::new(2., 0.2, 5, size, &shot).unwrap();
    a.tick(2.2, (108, 192), &shot);
    assert!(a.stopped());
    a.hold(99999.);
    assert_eq!(data_size(&a.finish()), 1);
    let mut b = MjpegArchive::new(2., 0.2, 5, size, &shot).unwrap();
    b.hold(1e100);
    assert_eq!(b.frames(), 25);
    assert!(b.stopped());
    assert_eq!(data_size(&b.finish()), 25);
}
