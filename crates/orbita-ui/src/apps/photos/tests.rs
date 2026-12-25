#[path = "../../../../../scripts/fixtures/recording.rs"]
mod fixture;

use super::*;
use crate::{
    apps::Request,
    geom::Rect,
    input::{FrameInput, Key, KeyEvent, Modifiers, MouseButtons},
    shell::{Settings, Stats},
    system::DemoSystem,
    ui::Ui,
};
use alloc::{format, vec::Vec};

const ALBUM: &str = "/home/user/roll";
const FIRST: &str = "/home/user/roll/01 sample.ppm";
const SECOND: &str = "/home/user/roll/02 photo.png";
const RAW: &[u8] =
    b"P3\n4 2\n255\n255 0 0 255 255 0 0 255 0 0 0 255\n255 0 0 255 255 0 0 255 0 0 0 255\n";

struct Viewer {
    app: Photos,
    sys: Box<dyn SystemPort>,
    settings: Settings,
    ui: Ui,
    input: FrameInput,
    requests: Vec<Request>,
}

impl Viewer {
    fn new(phone: bool) -> Self {
        let mut sys = DemoSystem::boxed();
        sys.mkdir(ALBUM).unwrap();
        sys.write_file(FIRST, RAW).unwrap();
        sys.write_file(
            SECOND,
            include_bytes!("../../../../../assets/wallpapers/previews/alpine.png"),
        )
        .unwrap();
        let mut ui = Ui::new();
        ui.touch = phone;
        ui.look.animations = false;
        let app = Photos::new(Some(FIRST), sys.as_mut());
        let input = FrameInput {
            width: if phone { 360 } else { 800 },
            height: if phone { 800 } else { 640 },
            scale: 1.,
            time: 2.,
            ..Default::default()
        };
        let mut view = Self {
            app,
            sys,
            settings: Default::default(),
            ui,
            input,
            requests: Vec::new(),
        };
        view.advance();
        view
    }

    fn advance(&mut self) {
        self.input.time += 0.05;
        self.ui.begin(&self.input);
        self.ui.route_popup_keyboard();
        let r = self.ui.screen();
        self.app.ui(
            &mut AppCx {
                sys: self.sys.as_mut(),
                ui: &mut self.ui,
                settings: &mut self.settings,
                stats: &Stats::default(),
                requests: &mut self.requests,
                focused: true,
                wid: 77,
            },
            r,
        );
        self.ui.end();
        self.input.keys.clear();
    }

    fn pointer(&mut self, x: f32, y: f32, down: bool) {
        self.input.mouse = Some(Vec2::new(x, y));
        self.input.buttons = MouseButtons(if down { MouseButtons::LEFT } else { 0 });
        self.advance();
    }

    fn tap(&mut self, x: f32, y: f32) {
        self.pointer(x, y, true);
        self.pointer(x, y, false);
    }

    fn press(&mut self, key: Key, ctrl: bool) {
        self.input.keys.push(KeyEvent {
            key,
            mods: Modifiers {
                ctrl,
                ..Default::default()
            },
            down: true,
        });
        self.advance();
    }

    fn rect(&self) -> Rect {
        let card = self
            .ui
            .p
            .frame()
            .previews
            .iter()
            .find(|p| p.stream.is_some())
            .unwrap()
            .card;
        Rect::new(
            card[0] as f32,
            card[1] as f32,
            card[2] as f32,
            card[3] as f32,
        )
    }
}

#[test]
fn desktop_and_touch_double_press_zoom_then_fit_and_cancel_chrome_timer() {
    for phone in [false, true] {
        let mut v = Viewer::new(phone);
        let before = v.rect();
        let (x, y) = (before.x + before.w * 0.6, before.center().y);
        for _ in 0..2 {
            v.tap(x, y);
        }
        let after = v.rect();
        assert!((after.w / before.w - 8.).abs() < 0.01);
        assert!(((x - after.x) / after.w - 0.60).abs() < 0.01);
        v.input.time += 0.9;
        v.advance();
        assert!(!v.app.gesture.hidden);
        v.pointer(x, y, true);
        v.pointer(x - 80., y + 44., true);
        v.pointer(x - 80., y + 44., false);
        assert!(v.rect().x < after.x);
        assert_eq!(v.app.album.index, 0);
        v.tap(x, y);
        v.tap(x, y);
        assert_eq!(before, v.rect());
    }
}

#[test]
fn phone_single_tap_hides_actions_but_swipe_only_navigates() {
    let mut v = Viewer::new(true);
    v.tap(165., 360.);
    v.input.time += 0.6;
    v.advance();
    assert!(v.app.gesture.hidden);
    v.pointer(292., 351., true);
    v.pointer(176., 356., true);
    v.pointer(56., 351., false);
    v.advance();
    assert_eq!(v.app.selected_path().as_deref(), Some(SECOND));
    assert_eq!(v.app.zoom.target, Pose::default());
    v.pointer(140., 373., true);
    v.pointer(145., 210., false);
    assert!(v.app.info);
    v.tap(170., 200.);
    assert!(!v.app.info);
    v.pointer(145., 210., true);
    v.pointer(145., 424., false);
    assert!(v.app.gallery);
}

#[test]
fn rotation_and_repeated_export_do_not_overwrite_or_depend_on_source_path() {
    let mut v = Viewer::new(false);
    v.press(Key::Char('r'), false);
    let im = v.app.image.as_ref().unwrap();
    assert_eq!(im.image.dimensions(), (2, 4));
    assert_eq!(im.turns, 1);
    v.sys.write_file(FIRST, b"External write").unwrap();
    let taken = "/home/user/roll/01 sample-1.png";
    v.sys.write_file(taken, b"Another picture").unwrap();
    for n in [2, 3] {
        v.press(Key::Char('s'), true);
        let path = format!("/home/user/roll/01 sample-{n}.png");
        assert_eq!(v.app.album.entries[n].path, path);
        assert!(v.app.cards.get(&n).is_some_and(Option::is_some));
        let image = Task::Open {
            path: path.clone(),
            small: false,
        }
        .snapshot(v.sys.as_mut())
        .unwrap()
        .run();
        let Some(Output::Picture(image)) = image else {
            panic!("Missing {path}")
        };
        assert_eq!(image.image.dimensions(), (2, 4));
        assert_eq!(image.histogram, v.app.image.as_ref().unwrap().histogram);
        assert!(matches!(v.requests.last(), Some(Request::Notify(_))));
    }
    assert_eq!(v.sys.read_file(FIRST).unwrap(), b"External write");
    assert_eq!(v.sys.read_file(taken).unwrap(), b"Another picture");
}

#[test]
fn favorites_survive_reopen_and_removing_the_final_one_returns_to_library() {
    let mut v = Viewer::new(false);
    for _ in 0..2 {
        v.press(Key::Char('d'), false);
        v.press(Key::Right, false);
    }
    v.app = Photos::new(Some(ALBUM), v.sys.as_mut());
    v.app.album.filter(true);
    assert_eq!(v.app.album.visible, [0, 1]);
    v.press(Key::Enter, false);
    assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
    v.press(Key::Char('d'), false);
    assert_eq!(v.app.selected_path().as_deref(), Some(SECOND));
    v.press(Key::Char('d'), false);
    assert!(v.app.gallery && v.app.album.visible.is_empty());
    v.press(Key::Enter, false);
    assert!(v.app.gallery);
}

#[test]
fn multiple_file_kinds_open_in_process_without_shell_parsing() {
    for ext in [
        "png", "JPEG", "JpG", "webp", "ico", "gif", "bmp", "pbm", "pgm", "ppm", "pnm", "tga", "qoi",
    ] {
        let path = format!("/home/user/picture ; open video.{ext}");
        let mut requests = Vec::new();
        crate::apps::explorer::open_document(path.clone(), &mut requests);
        assert_eq!(requests, [Request::Open(AppKind::Photos, Some(path))]);
    }
}

#[test]
fn slideshow_uses_deadlines_and_skip_does_not_leave_more_decodes_running() {
    let mut v = Viewer::new(false);
    v.press(Key::Space, false);
    let deadline = v.app.slide.unwrap();
    v.input.time = deadline - 0.2;
    v.advance();
    assert_eq!(v.app.album.index, 0);
    v.input.time = deadline;
    v.advance();
    assert_eq!(v.app.album.index, 1);
    v.press(Key::Home, false);
    assert!(v.app.slide.is_none());
    v.input.time = deadline + 1000.;
    v.advance();
    assert_eq!(v.app.album.index, 0);
    assert_eq!(v.app.image.as_ref().unwrap().image.dimensions(), (4, 2));
}

#[test]
fn background_export_owns_old_pixels_after_minimize_close_and_opening_another_file() {
    use crate::{apps::App, shell::Desktop};
    use core::task::Poll;

    struct Delayed(usize, Option<Output>);
    impl ThumbnailTicket<Output> for Delayed {
        fn poll(&mut self) -> Poll<Option<Output>> {
            if self.0 == 0 {
                return Poll::Ready(self.1.take());
            }
            self.0 -= 1;
            Poll::Pending
        }
    }

    for phone in [false, true] {
        let viewer = Viewer::new(phone);
        let mut d = Desktop::new(viewer.sys);
        if phone {
            d.enable_phone();
        }
        d.settings.look.animations = false;
        let mut input = FrameInput {
            width: 800,
            height: 720,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        let original = d.open(AppKind::Photos, Some(FIRST));
        d.frame_without_cursor(&input);
        let App::Photos(app) = &mut d.windows.last_mut().unwrap().app else {
            panic!()
        };
        let result = Task::Export(app.image.clone().unwrap())
            .snapshot(d.sys.as_mut())
            .unwrap()
            .run();
        app.pending = Some(Pending {
            operation: Operation::Save { background: false },
            closed: false,
            load: None,
            ticket: Some(Box::new(Delayed(2, result))),
            polled_at: None,
        });
        d.set_minimized(original, true);
        let opened = d.open(AppKind::Photos, Some(SECOND));
        assert_ne!(opened, original);
        d.close(original);
        for time in [2., 3.] {
            input.time = time;
            d.frame_without_cursor(&input);
            assert!(d.windows.iter().any(|w| w.id == original && w.closing));
            assert!(d.sys.read_file("/home/user/roll/01 sample-1.png").is_err());
        }
        input.time = 4.;
        d.frame_without_cursor(&input);
        assert!(d.windows.iter().all(|w| w.id != original));
        assert!(d.windows.iter().any(|w| w.id == opened && !w.closing));
        let bytes = d.sys.read_file("/home/user/roll/01 sample-1.png").unwrap();
        assert_eq!(bytes.get(16..24), Some(&[0, 0, 0, 4, 0, 0, 0, 2][..]));
    }
}

const CLIP: &str = "/home/user/roll/03 Чайки.mov";

impl Viewer {
    fn mixed(phone: bool) -> Self {
        let mut view = Self::new(phone);
        view.sys
            .write_file(CLIP, include_bytes!("../video/fixtures/spiral.mov"))
            .unwrap();
        view.app = Photos::new(Some(ALBUM), view.sys.as_mut());
        for _ in 0..6 {
            view.advance();
        }
        view
    }

    fn text(&mut self, s: &str) {
        self.input.text.push_str(s);
        self.advance();
        self.input.text.clear();
    }
}

#[test]
fn mixed_library_has_real_posters_and_enters_video_on_both_layouts() {
    for phone in [false, true] {
        let mut v = Viewer::mixed(phone);
        assert_eq!(v.app.album.grid, [0, 1, 2]);
        assert_eq!(v.app.album.visible, [0, 1]);
        assert_eq!(v.app.album.counts, [2, 1, 0]);
        assert_eq!(v.app.durations.get(&2), Some(&0.25));
        let poster = &v.app.cards.get(&2).unwrap().as_ref().unwrap().1;
        assert_eq!(poster.dimensions(), (192, 108));
        v.press(Key::End, false);
        v.press(Key::Char('d'), false);
        assert!(v.app.album.starred(2));
        v.press(Key::Enter, false);
        assert!(v.app.gallery);
        assert!(
            matches!(v.requests.last(),Some(Request::Open(AppKind::Video,Some(path))) if path==CLIP)
        );
        if phone {
            v.tap(180., 756.);
            assert_eq!(v.app.album.scope, album::Scope::Videos);
            assert!(v.app.album.visible.is_empty());
            assert_eq!(v.app.album.grid, [2]);
            v.requests.clear();
            v.tap(60., 145.);
            assert!(
                matches!(v.requests.last(),Some(Request::Open(AppKind::Video,Some(path))) if path==CLIP)
            );
            v.tap(48., 756.);
            assert_eq!(v.app.album.grid, [0, 1, 2]);
        }
        v.press(Key::Home, false);
        v.press(Key::Enter, false);
        assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
        v.press(Key::Right, false);
        assert_eq!(v.app.selected_path().as_deref(), Some(SECOND));
        v.press(Key::Right, false);
        assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
    }
}

#[test]
fn unicode_search_keeps_shortcut_keys_in_the_field_and_opens_the_result() {
    for phone in [false, true] {
        let mut v = Viewer::mixed(phone);
        v.press(Key::Char('f'), true);
        v.input.text.push('d');
        v.press(Key::Char('d'), false);
        v.input.text.clear();
        assert_eq!(v.app.album.query, "d");
        assert!(!v.app.album.starred(0));
        v.press(Key::Escape, false);
        assert_eq!(v.app.album.grid.len(), 3);
        v.press(Key::Char('f'), true);
        v.text("чАЙ");
        assert_eq!(v.app.album.grid, [2]);
        v.press(Key::Enter, false);
        v.press(Key::Enter, false);
        assert!(
            matches!(v.requests.last(),Some(Request::Open(AppKind::Video,Some(path))) if path==CLIP)
        );
    }
}

#[test]
fn album_form_saves_and_folder_refresh_keeps_the_source_query() {
    let mut v = Viewer::mixed(false);
    v.press(Key::Char('n'), true);
    v.text("Море");
    v.press(Key::Enter, false);
    assert_eq!(v.app.album.scope, album::Scope::Album("Море".into()));
    assert!(v.app.album.grid.is_empty());
    let mut catalog = collections::Collections::load(v.sys.as_mut());
    catalog.toggle(v.sys.as_mut(), "Море", FIRST).unwrap();
    catalog.toggle(v.sys.as_mut(), "Море", CLIP).unwrap();
    v.press(Key::F(5), false);
    assert_eq!(v.app.album.grid, [0, 2]);
    v.press(Key::Char('f'), true);
    v.text("sAm");
    v.press(Key::Enter, false);
    v.press(Key::Enter, false);
    assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
    v.press(Key::F(5), false);
    assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
    assert_eq!(v.app.album.scope, album::Scope::Album("Море".into()));
    assert_eq!(v.app.album.query, "sAm");
    assert_eq!(v.app.album.grid, [0]);
    let combined = Photos::new(None, v.sys.as_mut());
    assert!(combined.album.entries.iter().any(|e| e.path == CLIP));
}

#[test]
fn long_press_opens_item_actions_without_starting_playback_on_release() {
    let mut v = Viewer::mixed(true);
    v.pointer(290., 154., true);
    v.input.time += 0.6;
    v.pointer(290., 154., true);
    assert!(v.ui.popup.is_some());
    v.pointer(290., 154., false);
    assert!(v.app.gallery);
    assert!(!v.requests.iter().any(|r| matches!(r, Request::Open(..))));
}

#[test]
fn filmstrip_previews_until_release_and_reverts_a_vertical_cancel() {
    let mut v = Viewer::new(true);
    for _ in 0..4 {
        v.advance();
    }
    let old = v.app.image.as_ref().unwrap().clone();
    v.pointer(160., 718., true);
    v.pointer(200., 718., true);
    assert_eq!(v.app.page.strip, Some((0, 1)));
    assert!(Arc::ptr_eq(&old, v.app.image.as_ref().unwrap()));
    v.pointer(200., 545., false);
    assert_eq!(v.app.selected_path().as_deref(), Some(FIRST));
    assert!(v.app.page.strip.is_none());
    v.pointer(160., 718., true);
    v.pointer(200., 718., true);
    v.pointer(200., 718., false);
    v.advance();
    assert_eq!(v.app.selected_path().as_deref(), Some(SECOND));
}

#[test]
fn swipe_draws_a_neighbor_then_settles_without_retaining_a_second_picture() {
    let mut v = Viewer::new(true);
    v.ui.look.animations = true;
    v.input.time += 0.9;
    for _ in 0..5 {
        v.advance();
    }
    let original = v.rect();
    v.pointer(290., 383., true);
    v.pointer(250., 383., true);
    assert!(v.rect().x < original.x);
    v.pointer(250., 383., false);
    v.advance();
    assert!(v.rect().x < original.x);
    v.input.time += 0.4;
    v.advance();
    assert_eq!(original, v.rect());
    v.pointer(304., 390., true);
    v.pointer(114., 390., true);
    assert!(
        v.ui.p
            .frame()
            .previews
            .iter()
            .any(|image| image.stream.is_none() && image.card[2] > 240)
    );
    v.pointer(90., 390., false);
    v.advance();
    assert_eq!(v.app.selected_path().as_deref(), Some(SECOND));
    v.input.time += 0.4;
    v.advance();
    assert!((v.rect().center().x - 180.).abs() < 2.);
}

#[test]
fn card_eviction_follows_last_use_not_the_folder_index() {
    let mut v = Viewer::new(true);
    v.app.cards.clear();
    v.app.accessed.clear();
    for i in 0..MAX_CARDS {
        v.app.cache(i, None);
    }
    v.app.touch_card(0);
    v.app.cache(430, None);
    assert_eq!(v.app.cards.len(), MAX_CARDS);
    assert!(v.app.cards.contains_key(&0));
    assert!(!v.app.cards.contains_key(&1));
}

#[test]
fn combined_favorites_find_nested_files_and_invalid_data_is_not_replaced() {
    let mut v = Viewer::mixed(false);
    v.press(Key::Char('d'), false);
    let starred = Photos::new(Some("orbita:photos/starred"), v.sys.as_mut());
    assert_eq!(starred.album.grid.len(), 1);
    assert_eq!(starred.album.entries[starred.album.grid[0]].path, FIRST);
    let path = "/home/user/.orbita-photo-stars";
    v.sys.write_file(path, b"future-format\n").unwrap();
    v.press(Key::Char('d'), false);
    assert_eq!(v.sys.read_file(path).unwrap(), b"future-format\n");
    assert!(v.app.album.starred(0));
}

#[test]
fn opening_a_stale_album_store_cannot_overwrite_an_external_edit() {
    let mut v = Viewer::mixed(false);
    let mut other = collections::Collections::load(v.sys.as_mut());
    other.create(v.sys.as_mut(), "Архив", Some(CLIP)).unwrap();
    let stale = v
        .app
        .album
        .catalog
        .create(v.sys.as_mut(), "Из отпуска", Some(FIRST));
    assert_eq!(stale, Err(collections::Issue::Changed));
    assert_eq!(other, collections::Collections::load(v.sys.as_mut()));
    v.press(Key::F(5), false);
    assert_eq!(v.app.album.catalog, other);
}

#[test]
fn animated_photos_start_by_preference_pause_export_and_rotate_the_visible_frame() {
    let mut v = Viewer::new(true);
    let path = "/home/user/roll/anim.gif";
    v.sys
        .write_file(
            path,
            &crate::gfx::bitmap::photos::test_gif(ai_gif::Repeat::Infinite),
        )
        .unwrap();
    v.app = Photos::new(Some(path), v.sys.as_mut());
    v.advance();
    assert!(v.app.is_motion());
    assert!(!v.app.motion_playing());
    let first = v.app.image.as_ref().unwrap().identity();
    v.input.time += 0.20;
    v.advance();
    assert_eq!(v.app.image.as_ref().unwrap().identity(), first);
    v.press(Key::Space, false);
    v.input.time += 0.125;
    v.advance();
    assert_ne!(v.app.image.as_ref().unwrap().identity(), first);
    v.press(Key::Space, false);
    assert!(!v.app.motion_playing());
    let frozen = v.app.image.as_ref().unwrap().clone();
    v.input.time += 0.4;
    v.advance();
    assert!(Arc::ptr_eq(v.app.image.as_ref().unwrap(), &frozen));
    v.press(Key::Char('s'), true);
    let exported = v.sys.read_file("/home/user/roll/anim-1.png").unwrap();
    assert_eq!(exported, frozen.image.encode_png().unwrap());
    v.press(Key::Char('r'), false);
    assert!(!v.app.is_motion());
    assert_eq!(v.app.image.as_ref().unwrap().image.dimensions(), (1, 2));
    v.ui.look.animations = true;
    v.press(Key::F(5), false);
    v.advance();
    assert!(v.app.motion_playing());
}

#[test]
fn rotation_keeps_the_phone_grid_accessible_and_restores_portrait_columns() {
    let mut v = Viewer::mixed(true);
    let d = v.ui.views.photos;
    v.input.width = 1040;
    v.input.height = 378;
    v.advance();
    assert_eq!(v.app.browse.columns, d.landscape_columns);
    v.tap(520., 40.);
    v.advance();
    assert_eq!(v.app.album.scope, super::album::Scope::Videos);
    v.tap(334., 40.);
    v.advance();
    assert_eq!(v.app.album.scope, super::album::Scope::All);
    v.input.width = 480;
    v.input.height = 920;
    v.advance();
    assert_eq!(v.app.browse.columns, d.columns);
    v.tap(60., 156.);
    assert!(!v.app.gallery);
}

#[test]
fn recording_cards_have_duration_and_open_with_the_native_mixer_without_entering_a_slideshow() {
    for phone in [false, true] {
        let mut v = Viewer::mixed(phone);
        let path = "/home/user/roll/04 Поле.mp3";
        v.sys
            .write_file(path, include_bytes!("../video/fixtures/chart.mp3"))
            .unwrap();
        v.app = Photos::new(Some(ALBUM), v.sys.as_mut());
        for _ in 0..9 {
            v.advance();
        }
        assert_eq!(v.app.album.grid, [0, 1, 2, 3]);
        assert_eq!(v.app.album.visible, [0, 1]);
        assert_eq!(v.app.album.counts, [2, 1, 0]);
        assert_eq!(v.app.album.audio_count, 1);
        assert_eq!(v.app.durations.get(&3), Some(&2.));
        assert!(v.app.cards.get(&3).unwrap().is_none(), "no dummy picture");
        if phone {
            v.tap(207., 756.);
        } else {
            v.app.album.scope = album::Scope::Audio;
            v.app.album.rebuild();
        }
        assert_eq!(v.app.album.scope, album::Scope::Audio);
        assert_eq!(v.app.album.grid, [3]);
        assert!(v.app.album.visible.is_empty());
        v.press(Key::Home, false);
        v.press(Key::Enter, false);
        assert!(matches!(v.requests.last(),
            Some(Request::Open(AppKind::Video, Some(p))) if p == path));
        v.app.album.scope = album::Scope::Videos;
        v.app.album.rebuild();
        assert_eq!(v.app.album.grid, [2]);
    }
}

#[test]
fn recording_cards_share_embedded_art_and_drop_old_labels_on_refresh() {
    let mut v = Viewer::mixed(true);
    let path = "/home/user/roll/04 Каскад.mp3";
    v.sys.write_file(path, &fixture::chart()).unwrap();
    v.app = Photos::new(Some(ALBUM), v.sys.as_mut());
    for _ in 0..10 {
        v.advance();
    }
    let (title, artist) = v.app.labels.get(&3).unwrap();
    assert_eq!(
        (title.as_str(), artist.as_str()),
        ("Проверка стерео", "Orbita Lab")
    );
    let (w, h) = v
        .app
        .cards
        .get(&3)
        .unwrap()
        .as_ref()
        .unwrap()
        .1
        .dimensions();
    assert!(w * h <= 32768);
    v.sys
        .write_file(path, include_bytes!("../video/fixtures/chart.mp3"))
        .unwrap();
    v.press(Key::F(5), false);
    for _ in 0..10 {
        v.advance();
    }
    assert!(!v.app.labels.contains_key(&3));
    assert!(v.app.cards.get(&3).unwrap().is_none());
}

#[test]
fn audio_row_opens_the_file_or_toggles_only_the_trailing_transport() {
    let mut v = Viewer::new(true);
    let song = "/home/user/roll/03.wav";
    v.sys
        .write_file(song, include_bytes!("../video/fixtures/spiral.wav"))
        .unwrap();
    v.settings.mixer.pcm = true;
    v.app = Photos::new(Some(ALBUM), v.sys.as_mut());
    v.app.album.scope = album::Scope::Audio;
    v.app.album.rebuild();
    for _ in 0..7 {
        v.advance();
    }
    assert!(v.app.contains_recording(song));
    assert_eq!(v.app.browse.columns, 1);
    assert!(v.app.signals.get(&2).unwrap().levels.is_some());
    v.pointer(293., 122., true);
    v.pointer(300., 122., false);
    assert!(v.requests.is_empty());
    v.tap(326., 122.);
    assert!(matches!(v.requests.pop(), Some(Request::PlayRecording(77, p)) if p == song));
    v.tap(102., 122.);
    assert!(matches!(v.requests.pop(), Some(Request::Open(AppKind::Video, Some(p))) if p == song));
    v.settings.mixer.pcm = false;
    v.tap(326., 122.);
    assert!(matches!(v.requests.pop(), Some(Request::Open(AppKind::Video, Some(p))) if p == song));
    v.app.browse.audio_grid = true;
    v.advance();
    assert_eq!(v.app.browse.columns, v.ui.views.photos.columns);
    v.app.browse.audio_grid = false;
    v.input.width = 1040;
    v.input.height = 480;
    v.advance();
    assert_eq!(v.app.browse.columns, 2);
}

#[test]
fn bounded_recording_previews_use_verified_audio_and_never_supply_a_fake_cover() {
    for bytes in [
        &include_bytes!("../video/fixtures/chart.mp3")[..],
        include_bytes!("../video/fixtures/chart.opus"),
        include_bytes!("../video/fixtures/chart.m4a"),
        include_bytes!("../video/fixtures/spiral.flac"),
        include_bytes!("../video/fixtures/spiral.wav"),
    ] {
        let Some(Output::Recording {
            signal,
            cover: None,
            ..
        }) = crate::apps::video::audio_card(bytes.to_vec())
        else {
            panic!()
        };
        assert!(signal.rate >= 8000 && matches!(signal.channels, 1 | 2));
        assert!(signal.levels.is_some_and(|a| a.iter().any(|n| *n > 0)));
    }
}

impl Viewer {
    fn contacts(&mut self, points: &[(u64, crate::TouchPhase, f32, f32)]) {
        self.input.touches = points
            .iter()
            .map(|&(id, phase, x, y)| crate::Touch {
                id,
                phase,
                position: Vec2::new(x, y),
            })
            .collect();
        let &(_, phase, x, y) = points.iter().find(|p| p.0 == 4).unwrap();
        self.pointer(
            x,
            y,
            !matches!(phase, crate::TouchPhase::End | crate::TouchPhase::Cancel),
        );
    }

    fn stack(&mut self) {
        use crate::TouchPhase::*;
        self.contacts(&[(4, Start, 62., 154.)]);
        self.input.time += 0.55;
        self.contacts(&[(4, Stationary, 62., 154.)]);
        assert!(self.app.browse.stack.holding());
        self.contacts(&[(4, Move, 100., 220.), (8, Start, 180., 154.)]);
        self.contacts(&[(8, End, 180., 154.), (4, Stationary, 100., 220.)]);
        assert_eq!(
            self.app.browse.stack.paths(&self.app.album).unwrap().len(),
            2
        );
    }
}

#[test]
fn stack_second_finger_adds_a_card_and_favorites_drop_is_an_idempotent_batch() {
    use crate::TouchPhase::*;
    let mut v = Viewer::mixed(true);
    v.stack();
    v.contacts(&[(4, Move, 90., 720.), (7, Start, 288., 154.)]);
    v.contacts(&[(4, Stationary, 90., 720.), (7, Move, 277., 211.)]);
    v.contacts(&[(4, Move, 90., 764.), (7, End, 288., 154.)]);
    v.contacts(&[(4, End, 90., 764.)]);
    assert!(v.app.album.starred(0) && v.app.album.starred(1));
    assert!(!v.app.album.starred(2));
    assert!(!v.app.browse.stack.active());
    assert!(v.app.gallery);
    assert!(v.requests.iter().all(|r| !matches!(r, Request::Open(..))));
    v.stack();
    v.contacts(&[(4, Move, 90., 764.)]);
    v.contacts(&[(4, End, 90., 764.)]);
    assert!(v.app.album.starred(0) && v.app.album.starred(1));
}

#[test]
fn stack_interruption_and_desktop_escape_cannot_add_items() {
    use crate::TouchPhase::*;
    let mut v = Viewer::mixed(true);
    v.stack();
    v.contacts(&[(4, Cancel, 90., 764.)]);
    assert!(!v.app.browse.stack.active());
    assert!(!v.app.album.starred(0));
    let mut desktop = Viewer::mixed(false);
    desktop.press(Key::Home, false);
    desktop.press(Key::Space, true);
    desktop.press(Key::Right, false);
    desktop.press(Key::Space, true);
    assert_eq!(
        desktop
            .app
            .browse
            .stack
            .paths(&desktop.app.album)
            .unwrap()
            .len(),
        2
    );
    desktop.press(Key::Escape, false);
    assert!(!desktop.app.browse.stack.active());
    assert!(!desktop.app.album.starred(0));
}

#[test]
fn stack_album_commit_is_all_or_nothing_and_keeps_files_unmodified() {
    let mut v = Viewer::mixed(true);
    let items = &mut v.app.album.catalog;
    items.create(v.sys.as_mut(), "Море", Some(SECOND)).unwrap();
    let before = items.clone();
    assert!(
        items
            .insert(
                v.sys.as_mut(),
                "Море",
                alloc::vec![FIRST.into(), "/etc/private".into()],
                false
            )
            .is_err()
    );
    assert_eq!(*items, before);
    items
        .insert(
            v.sys.as_mut(),
            "Море",
            alloc::vec![FIRST.into(), SECOND.into(), CLIP.into()],
            false,
        )
        .unwrap();
    assert_eq!(items.entries["Море"].len(), 3);
    assert_eq!(*items, collections::Collections::load(v.sys.as_mut()));
    assert_eq!(v.sys.read_file(FIRST).unwrap(), RAW);
}

#[test]
fn desktop_drag_hands_only_one_eligible_photo_to_the_shell_beyond_the_window() {
    for (source, extra, transfers) in [(0, false, false), (1, true, false), (1, false, true)] {
        let mut v = Viewer::mixed(false);
        let x = (source as f32 + 0.5) * 800. / v.app.browse.columns as f32;
        if extra {
            v.press(Key::Home, false);
            v.press(Key::Space, true);
        }
        v.pointer(x, 115., true);
        v.pointer(x + 19., 125., true);
        assert!(v.app.browse.stack.holding());
        assert!(!v.ui.files.active());
        v.pointer(840., 136., true);
        assert_eq!(v.ui.files.active(), transfers);
        assert_eq!(v.app.browse.stack.active(), !transfers);
        assert!(v.requests.iter().all(|r| !matches!(r, Request::Open(..))));
        assert!(v.app.gallery);
    }
}

#[test]
fn one_lifted_photo_offers_only_a_copy_to_active_applications() {
    use crate::TouchPhase::*;
    let mut v = Viewer::mixed(true);
    v.ui.file_recipients = true;
    let before = v.sys.read_file(SECOND).unwrap();
    v.contacts(&[(4, Start, 180., 154.)]);
    v.input.time += 0.55;
    v.contacts(&[(4, Stationary, 180., 154.)]);
    assert!(v.app.browse.stack.holding());
    v.contacts(&[(4, Move, 250., 764.)]);
    v.contacts(&[(4, End, 250., 764.)]);
    assert!(
        v.requests
            .iter()
            .any(|r| matches!(r, Request::ShareWithApp(p) if p==SECOND))
    );
    assert_eq!(v.sys.read_file(SECOND).unwrap(), before);
    assert!(!v.app.browse.stack.active());
    v.requests.clear();
    v.stack();
    v.contacts(&[(4, Move, 250., 764.)]);
    v.contacts(&[(4, End, 250., 764.)]);
    assert!(
        v.requests
            .iter()
            .all(|r| !matches!(r, Request::ShareWithApp(_)))
    );
}

#[test]
fn per_photo_share_menu_rechecks_its_receivers_before_handoff() {
    use crate::TouchPhase::*;
    for (at_open, at_pick) in [(false, false), (true, false), (true, true)] {
        let mut v = Viewer::mixed(true);
        v.ui.file_recipients = at_open;
        v.contacts(&[(4, Start, 180., 154.)]);
        v.input.time += 0.55;
        v.contacts(&[(4, Stationary, 180., 154.)]);
        v.contacts(&[(4, End, 180., 154.)]);
        let item = v.ui.popup.as_ref().unwrap().items.iter().position(|item| {
            matches!(
                item.label.as_str(),
                "Передать в приложение…" | "Share with app…"
            )
        });
        assert_eq!(item.is_some(), at_open);
        v.input.touches.clear();
        v.ui.file_recipients = at_pick;
        if let Some(i) = item {
            for _ in 0..i {
                v.press(Key::Down, false);
            }
            v.press(Key::Enter, false);
            v.advance();
        }
        assert_eq!(
            v.requests
                .iter()
                .filter(|r| matches!(r, Request::ShareWithApp(p) if p==SECOND))
                .count(),
            usize::from(at_open && at_pick)
        );
    }
}
