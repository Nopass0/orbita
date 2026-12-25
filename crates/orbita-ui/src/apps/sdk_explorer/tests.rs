use super::location::normalize;

#[test]
fn literal_segments_spaces_unicode_root_and_invalid_input() {
    for (base, typed, expected) in [
        ("/home/user", "./Документы/../Мои папки/$a'~/", "/home/user/Мои папки/$a'~"),
        ("/elsewhere", "//home///user/./ пробелы /", "/home/user/ пробелы "),
        ("/home/user", "../../../..", "/"),
        ("/home/user", ".", "/home/user"),
    ] {
        assert_eq!(normalize(base, typed).as_deref(), Some(expected));
    }
    assert_eq!(normalize("/", ""), None);
    assert_eq!(normalize("/", "x\0y"), None);
}

#[cfg(feature = "system")]
mod frames {
    use super::super::*;
    use alloc::rc::Rc;
    use core::cell::Cell;
    use crate::{
        geom::Vec2,
        input::{FrameInput, KeyEvent, Modifiers},
        shell::{Settings, Stats}, system::DemoSystem, ui::Ui,
    };

    /// Observe listing, usage and thumbnail reads against the in-memory system.
    struct CountingSystem {
        inner: alloc::boxed::Box<dyn SystemPort>,
        calls: Rc<Cell<(usize, usize)>>,
        image_reads: Rc<Cell<usize>>,
    }

    impl SystemPort for CountingSystem {
        fn info(&self) -> crate::system::SysInfo { self.inner.info() }
        fn exec(&mut self, line: &str) -> crate::system::ExecOutput { self.inner.exec(line) }
        fn exec_at(&mut self, cwd: &mut String, line: &str) -> crate::system::ExecOutput { self.inner.exec_at(cwd, line) }
        fn cwd(&self) -> String { self.inner.cwd() }
        fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
            let (list, usage) = self.calls.get();
            self.calls.set((list + 1, usage));
            self.inner.list_dir(path)
        }
        fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
            if image_path(path) { self.image_reads.set(self.image_reads.get() + 1); }
            self.inner.read_file(path)
        }
        fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> { self.inner.write_file(path, data) }
        fn remove(&mut self, path: &str) -> Result<(), String> { self.inner.remove(path) }
        fn mkdir(&mut self, path: &str) -> Result<(), String> { self.inner.mkdir(path) }
        fn disk_usage(&mut self) -> (u64, u64) {
            let (list, usage) = self.calls.get();
            self.calls.set((list, usage + 1));
            self.inner.disk_usage()
        }
        fn clock(&self) -> Option<crate::system::WallClock> { self.inner.clock() }
        fn network(&self) -> String { self.inner.network() }
    }

    struct Harness {
        app: ExplorerApp,
        sys: alloc::boxed::Box<dyn SystemPort>,
        ui: Ui,
        calls: Rc<Cell<(usize, usize)>>,
        image_reads: Rc<Cell<usize>>,
    }

    impl Harness {
        fn new() -> Self {
            let mut sys = DemoSystem::boxed();
            sys.mkdir("/home/user/Папка с пробелом/Вложенная").unwrap();
            sys.mkdir("/home/user/Буквально $тест").unwrap();
            sys.write_file("/home/user/файл.txt", b"unchanged").unwrap();
            let calls = Rc::new(Cell::new((0, 0)));
            let image_reads = Rc::new(Cell::new(0));
            let mut sys = alloc::boxed::Box::new(CountingSystem {
                inner: sys, calls: calls.clone(), image_reads: image_reads.clone(),
            });
            let app = ExplorerApp::new("/home/user", sys.as_mut());
            Self { app, sys, ui: Ui::new(), calls, image_reads }
        }

        fn frame(&mut self, keys: &[(Key, bool)], text: &str, focused: bool) -> Vec<Request> {
            let input = FrameInput {
                width: 900, height: 600, scale: 1.0,
                time: self.ui.now + 0.1,
                keys: keys.iter().map(|&(key, ctrl)| KeyEvent {
                    down: true, key,
                    mods: Modifiers { ctrl, ..Default::default() },
                }).collect(),
                mods: Modifiers { ctrl: keys.last().is_some_and(|&(_, ctrl)| ctrl), ..Default::default() },
                text: String::from(text),
                ..Default::default()
            };
            self.draw(&input, focused)
        }

        fn draw(&mut self, input: &FrameInput, focused: bool) -> Vec<Request> {
            self.ui.begin(input);
            let mut requests = Vec::new();
            let mut cx = AppCx {
                ui: &mut self.ui, sys: self.sys.as_mut(), settings: &mut Settings::default(),
                stats: &Stats::default(), requests: &mut requests, focused, wid: 1,
            };
            self.app.title_bar(&mut cx, Rect::new(180.0, 12.0, 460.0, 38.0));
            self.app.ui(&mut cx, Rect::new(25.0, 60.0, 860.0, 512.0));
            self.ui.end();
            requests
        }

        fn replace(&mut self, text: &str) -> Vec<Request> {
            self.frame(&[(Key::Char('l'), true)], "", true);
            self.frame(&[(Key::Enter, false)], text, true)
        }

        fn click(&mut self, x: f32, y: f32) -> Vec<Request> {
            let mut requests = Vec::new();
            for buttons in [0, 1, 0] {
                let input = FrameInput {
                    width: 900, height: 600, scale: 1., time: self.ui.now + 0.3,
                    mouse: Some(Vec2::new(x, y)), buttons: crate::input::MouseButtons(buttons),
                    ..Default::default()
                };
                requests.extend(self.draw(&input, true));
            }
            requests
        }

        fn scroll_files(&mut self, amount: f32) {
            let input = FrameInput {
                width: 900, height: 600, scale: 1., time: self.ui.now + 0.3,
                mouse: Some(Vec2::new(420., 240.)), wheel: Vec2::new(0., amount),
                ..Default::default()
            };
            self.draw(&input, true);
            self.draw(&FrameInput { wheel: Vec2::ZERO, time: input.time + 0.5, ..input }, true);
        }
    }

    #[test]
    fn stale_remote_listing_is_ignored_and_video_opens_in_a_separate_player() {
        let mut h = Harness::new();
        let Some(crate::apps::App::FilePanel(app)) = crate::apps::App::remote(
            "explorer", Some("/home"), h.sys.as_mut()) else { panic!() };
        h.app = app;
        let take = |a: &mut ExplorerApp| String::from_utf8(a.remote.as_mut().unwrap().take().unwrap()).unwrap();
        assert_eq!(take(&mut h.app), "list\n/home");
        h.app.go("/home/user", h.sys.as_mut());
        h.app.remote.as_mut().unwrap().reply(b"entries\n0\t1\tstale\n".to_vec());
        h.frame(&[], "", true);
        assert!(h.app.entries.is_empty());
        assert_eq!(take(&mut h.app), "list\n/home/user");
        h.app.remote.as_mut().unwrap().reply(b"entries\n0\t42\tclip.Y4M\n".to_vec());
        h.frame(&[], "", true);
        assert_eq!(h.app.entries[0].name, "clip.Y4M");
        h.frame(&[(Key::Home, false)], "", true);
        assert!(h.frame(&[(Key::Enter, false)], "", true).is_empty());
        assert_eq!(take(&mut h.app), "open\n/home/user/clip.Y4M");
        h.app.remote.as_mut().unwrap().reply(b"viewer\nvideo".to_vec());
        let requests = h.frame(&[], "", true);
        assert!(matches!(&requests[..], [Request::Open(AppKind::Video, Some(path))] if path == "/home/user/clip.Y4M"));
        h.frame(&[(Key::Delete, false)], "", true);
        assert_eq!(take(&mut h.app), "delete\n/home/user/clip.Y4M");
    }

    #[test]
    fn no_selection_shows_folder_details_and_hiding_the_panel_returns_its_width() {
        let mut h = Harness::new();
        h.app.go("/", h.sys.as_mut());
        h.click(760., 322.);
        assert_eq!(h.ui.clipboard.text(), "/");
        h.app.go("/home/user", h.sys.as_mut());
        h.click(760., 322.);
        assert_eq!(h.ui.clipboard.text(), "/home/user");
        assert!(h.app.details_visible);
        h.click(561., 31.);
        assert!(!h.app.details_visible);
        h.frame(&[(Key::Char('i'), true)], "", true);
        assert!(h.app.details_visible);
        let (layout, css) = h.app.panel.original_design();
        let layout = String::from(layout);
        let css = format!("{css}\nwidget {{ display: none; }}");
        assert!(h.app.panel.replace_design(&layout, &css));
        h.frame(&[], "", true);
        assert!(!h.app.details_visible);
        // At full width the fifth tile occupies the former details area.
        h.click(772., 128.);
        assert_eq!(h.app.selected, Some(4));
    }

    #[test]
    fn wheel_reaches_every_entry_in_both_layouts_and_selection_does_not_move_the_grid() {
        let mut h = Harness::new();
        h.sys.mkdir("/home/wheel").unwrap();
        for i in 0..14 {
            h.sys.write_file(&format!("/home/wheel/{i:02}.txt"), b"item").unwrap();
        }
        h.app.go("/home/wheel", h.sys.as_mut());
        h.frame(&[], "", true);
        for i in 0..14 {
            if i == 9 { h.scroll_files(1000.); }
            let x = 309. + (i % 3) as f32 * 116.;
            let y = 128. + (i / 3) as f32 * 124. - h.app.scroll;
            h.click(x, y);
            assert_eq!(h.app.selected, Some(i), "grid entry {i}");
        }
        assert!(h.app.scroll > 0.);
        h.click(625., 31.);
        assert_eq!(h.app.view, View::List);
        for i in 0..14 {
            if i == 11 { h.scroll_files(1000.); }
            let y = 122. + i as f32 * 38. - h.app.scroll;
            h.click(390., y);
            assert_eq!(h.app.selected, Some(i), "list entry {i}");
        }
        h.scroll_files(-1000.);
        h.click(390., 122.);
        assert_eq!(h.app.selected, Some(0));
    }

    #[test]
    fn hosted_buttons_keep_history_sidebar_and_current_directory_in_sync() {
        let mut h = Harness::new();
        h.click(625., 31.);
        assert_eq!(h.app.view, View::List);
        h.click(594., 31.);
        assert_eq!(h.app.view, View::Grid);
        h.click(108., 291.);
        assert_eq!(h.app.path, "/");
        h.click(195., 31.);
        assert_eq!(h.app.path, "/home/user");
        h.click(227., 31.);
        assert_eq!(h.app.path, "/");
        h.click(108., 111.);
        assert_eq!(h.app.path, "/home/user");
        h.click(108., 358.);
        assert_eq!(h.app.tag, Some(Tag::Work));
        h.click(108., 358.);
        assert_eq!(h.app.tag, None);
        h.click(490., 557.);
        assert_eq!(h.app.path, "/home");
        assert_eq!(h.click(632., 557.), [Request::Open(AppKind::Terminal, Some("/home".into()))]);
    }

    #[test]
    fn toolbar_and_detail_widgets_use_the_selected_entry_after_live_css_change() {
        let mut h = Harness::new();
        h.click(526., 557.);
        assert!(h.sys.list_dir("/home/user/Новая папка").is_ok());
        h.click(561., 557.);
        assert_eq!(h.sys.read_file("/home/user/Новый файл.txt").unwrap(), b"");
        let (layout, css) = h.app.panel.original_design();
        let layout = String::from(layout);
        let css = format!("{css}\n#open-document {{ height: 38px; }}");
        assert!(h.app.panel.replace_design(&layout, &css));
        let invalid = layout.replace("explorer.terminal", "explorer.not-an-action");
        assert!(!h.app.panel.replace_design(&invalid, &css));
        assert_eq!(h.click(760., 322.), [Request::Open(AppKind::Editor,
            Some("/home/user/Новый файл.txt".into()))]);
    }

    #[test]
    fn process_thumbnails_and_viewers_are_not_reissued_on_repaints() {
        let mut h = Harness::new();
        h.app.remote = Some(Default::default());
        h.app.reload(h.sys.as_mut());
        let take = |h: &mut Harness| String::from_utf8(h.app.remote.as_mut().unwrap().take().unwrap()).unwrap();
        assert_eq!(take(&mut h), "list\n/home/user");
        h.app.remote.as_mut().unwrap().reply(b"entries\n0\t1\ta.png\n0\t1\tb.jpg\n".to_vec());
        h.frame(&[], "", true);
        assert_eq!(take(&mut h), "thumbnail\n/home/user/a.png");
        for _ in 0..20 { h.frame(&[], "", true); }
        let card = orbita_sdk::view::workspace::files::thumbnail(&[123; 96 * 60 * 3]).unwrap();
        h.app.remote.as_mut().unwrap().reply(card.into_bytes());
        h.frame(&[], "", true);
        assert!(h.app.thumbnails[0].get().is_some());
        assert_eq!(take(&mut h), "thumbnail\n/home/user/b.jpg");
        h.app.remote.as_mut().unwrap().reply(b"rgb\nmalformed".to_vec());
        for _ in 0..20 { h.frame(&[], "", true); }
        assert!(h.app.remote.as_ref().unwrap().idle());
        assert_eq!(h.image_reads.get(), 0);
        assert!(h.frame(&[(Key::Home, false), (Key::Enter, false)], "", true).is_empty());
        assert_eq!(take(&mut h), "open\n/home/user/a.png");
        h.app.remote.as_mut().unwrap().reply(b"viewer\nvideo".to_vec());
        assert!(h.frame(&[], "", true).is_empty());
        h.frame(&[(Key::Enter, false)], "", true);
        assert_eq!(take(&mut h), "open\n/home/user/a.png");
        h.app.remote.as_mut().unwrap().reply(b"viewer\nimages".to_vec());
        assert!(matches!(&h.frame(&[], "", true)[..], [Request::OpenImage(path)] if path == "/home/user/a.png"));
    }

    #[test]
    fn thumbnails_finish_with_no_input_and_cache_both_success_and_failure() {
        let mut h = Harness::new();
        h.sys.mkdir("/home/photos").unwrap();
        let image = include_bytes!("../../../../../assets/wallpapers/previews/alpine.png");
        h.sys.write_file("/home/photos/a.png", image).unwrap();
        h.sys.write_file("/home/photos/b.jpg", b"damaged").unwrap();
        h.sys.write_file("/home/photos/c.png", image).unwrap();
        h.app.go("/home/photos", h.sys.as_mut());
        assert_eq!(h.image_reads.get(), 0);
        for expected in 1..=3 {
            h.frame(&[], "", true);
            assert_eq!(h.image_reads.get(), expected);
            assert_eq!(h.ui.anims.take_active(), expected < 3);
        }
        assert_eq!(h.app.thumbnails.iter().filter(|t| t.get().is_some()).count(), 2);
        h.frame(&[], "", true);
        assert_eq!(h.image_reads.get(), 3);
        assert!(!h.ui.anims.take_active());
    }

    #[test]
    fn keyboard_reveals_selected_rows_and_skips_offscreen_images() {
        let mut h = Harness::new();
        h.sys.mkdir("/home/list").unwrap();
        for i in 0..60 {
            h.sys.write_file(&format!("/home/list/{i:02}.txt"), b"item").unwrap();
        }
        h.sys.write_file("/home/list/z.png", b"invalid").unwrap();
        h.app.go("/home/list", h.sys.as_mut());
        h.frame(&[(Key::Home, false), (Key::Down, false)], "", true);
        assert_eq!(h.app.selected, Some(3));
        assert_eq!(h.image_reads.get(), 0);
        h.app.view = View::List;
        h.frame(&[(Key::End, false)], "", true);
        assert_eq!(h.app.selected, Some(60));
        assert!(h.app.scroll > 0.);
        h.frame(&[(Key::PageUp, false)], "", true);
        assert!(h.app.selected.unwrap() < 60);
        h.frame(&[(Key::Home, false)], "", true);
        assert_eq!(h.app.scroll, 0.);
    }

    #[test]
    fn valid_address_uses_the_first_listing_and_one_usage_query() {
        let mut h = Harness::new();
        h.calls.set((0, 0));
        h.replace("./Папка с пробелом");
        assert_eq!(h.app.path, "/home/user/Папка с пробелом");
        assert_eq!(h.calls.get(), (1, 1));
        assert!(h.app.entries.iter().any(|entry| entry.name == "Вложенная"));
        h.calls.set((0, 0));
        h.replace("./missing");
        assert_eq!(h.app.path, "/home/user/Папка с пробелом");
        assert_eq!(h.calls.get(), (1, 0));
    }

    #[test]
    fn resubmitting_current_path_keeps_selection_by_name_after_refresh() {
        let mut h = Harness::new();
        let index = h.app.entries.iter().position(|e| e.name == "файл.txt").unwrap();
        h.app.select_one(Some(index));
        h.sys.mkdir("/home/user/000").unwrap();
        h.replace(".");
        let actual = h.app.selected.unwrap();
        assert_ne!(actual, index, "test setup must shift the old entry index");
        assert_eq!(h.app.entries[actual].name, "файл.txt");
        assert!(h.app.back.is_empty());
    }

    #[test]
    fn empty_breadcrumb_area_selects_and_copies_absolute_path() {
        let mut h = Harness::new();
        let mut input = FrameInput { width: 900, height: 600, scale: 1.0, time: 1.0,
            mouse: Some(Vec2::new(520.0, 26.0)), ..Default::default() };
        for buttons in [0, 1, 0] {
            input.time += 0.3;
            input.buttons = crate::input::MouseButtons(buttons);
            h.draw(&input, true);
        }
        assert!(h.app.location.is_some());
        h.frame(&[(Key::Char('c'), true)], "", true);
        assert_eq!(h.ui.clipboard.text(), "/home/user");
        assert!(h.app.back.is_empty());
    }

    #[test]
    fn tags_filter_entries_and_range_plus_toggle_updates_selection() {
        let mut h = Harness::new();
        h.app.pick(1, false, false);
        h.app.pick(3, false, true);
        assert_eq!(h.app.picked.iter().copied().collect::<Vec<_>>(), [1, 2, 3]);
        h.app.pick(2, true, false);
        assert_eq!(h.app.picked.iter().copied().collect::<Vec<_>>(), [1, 3]);
        let tags = Tags::default().toggle_serialized(Tag::Work, "/home/user/файл.txt").unwrap();
        h.sys.write_file(tags::FILE, tags.as_bytes()).unwrap();
        h.app.tag = Some(Tag::Work);
        h.app.reload(h.sys.as_mut());
        assert_eq!(h.app.entries.len(), 1);
        assert_eq!(h.app.entries[0].name, "файл.txt");
    }

    #[test]
    fn frames_accept_absolute_relative_unicode_and_pasted_addresses() {
        let mut h = Harness::new();
        assert!(h.replace("/home/user/Папка с пробелом/Вложенная").is_empty());
        assert_eq!(h.app.path, "/home/user/Папка с пробелом/Вложенная");
        assert_eq!(h.app.back, ["/home/user"]);
        assert!(h.replace("../.././Буквально $тест").is_empty());
        assert_eq!(h.app.path, "/home/user/Буквально $тест");
        h.ui.clipboard.set_text("..").unwrap();
        h.frame(&[(Key::Char('l'), true)], "", true);
        h.frame(&[(Key::Char('v'), true)], "", true);
        assert!(h.frame(&[(Key::Enter, false)], "", true).is_empty());
        assert_eq!(h.app.path, "/home/user");
        assert!(h.app.location.is_none());
        assert!(h.ui.focus.is_none());
    }

    #[test]
    fn errors_and_cancel_do_not_open_files_or_change_history() {
        let mut h = Harness::new();
        h.app.selected = h.app.entries.iter().position(|e| e.name == "файл.txt");
        let selected = h.app.selected;
        assert!(selected.is_some());
        assert!(h.replace("файл.txt").is_empty());
        assert!(h.app.location.is_some());
        assert!(h.replace("не существует").is_empty());
        assert!(h.app.location.is_some());
        assert!(h.ui.keys_taken);
        assert!(h.frame(&[(Key::Escape, false), (Key::Enter, false), (Key::Backspace, false)], "", true).is_empty());
        assert!(h.ui.keys_taken);
        assert!(h.app.location.is_none());
        assert_eq!(h.app.path, "/home/user");
        assert_eq!(h.app.selected, selected);
        assert!(h.app.back.is_empty());
        assert_eq!(h.sys.read_file("/home/user/файл.txt").unwrap(), b"unchanged");
    }

    #[test]
    fn switching_windows_releases_explorer_keyboard_focus() {
        let mut h = Harness::new();
        h.frame(&[(Key::Char('l'), true)], "", true);
        assert!(h.app.location.is_some());
        h.frame(&[], "not addressed to Explorer", false);
        assert!(h.app.location.is_none());
        assert!(h.ui.focus.is_none());
        assert!(!h.ui.keys_taken);

        let mut editor = crate::apps::editor::EditorApp::new(
            Some("/home/user/файл.txt"), h.sys.as_mut(),
        );
        let input = FrameInput {
            width: 900, height: 600, scale: 1.0, time: h.ui.now + 0.1,
            text: String::from("!"),
            keys: [Key::End, Key::Char('s')].into_iter().map(|key| KeyEvent {
                down: true, key,
                mods: Modifiers { ctrl: key == Key::Char('s'), ..Default::default() },
            }).collect(),
            ..Default::default()
        };
        h.ui.begin(&input);
        editor.ui(&mut AppCx {
            ui: &mut h.ui, sys: h.sys.as_mut(), settings: &mut Settings::default(),
            stats: &Stats::default(), requests: &mut Vec::new(), focused: true, wid: 2,
        }, Rect::new(20.0, 60.0, 800.0, 500.0));
        h.ui.end();
        assert_eq!(h.sys.read_file("/home/user/файл.txt").unwrap(), b"unchanged!");
    }
}
