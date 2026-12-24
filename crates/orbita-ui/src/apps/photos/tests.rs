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
