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
        input::{FrameInput, KeyEvent, Modifiers},
        shell::{Settings, Stats}, system::DemoSystem, ui::Ui,
    };

    /// Counts only filesystem queries used by address submission, delegating
    /// all content and effects to the existing in-memory test system.
    struct CountingSystem {
        inner: alloc::boxed::Box<dyn SystemPort>,
        calls: Rc<Cell<(usize, usize)>>,
        image_reads: Rc<Cell<usize>>,
        #[cfg(feature = "source-window")]
        selection_reads: Rc<Cell<usize>>,
    }

    impl SystemPort for CountingSystem {
        #[cfg(feature = "source-window")]
        fn pick_source_window(&mut self, path: &str) -> Option<crate::system::source_window::Selection> {
            self.selection_reads.set(self.selection_reads.get()+1);
            self.inner.pick_source_window(path)
        }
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
        fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
            self.inner.read_optional(path, limit)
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
        #[cfg(feature = "source-window")]
        selection_reads: Rc<Cell<usize>>,
    }

    impl Harness {
        fn new() -> Self {
            let mut sys = DemoSystem::boxed();
            sys.mkdir("/home/user/Папка с пробелом/Вложенная").unwrap();
            sys.mkdir("/home/user/Буквально $тест").unwrap();
            sys.write_file("/home/user/файл.txt", b"unchanged").unwrap();
            let calls = Rc::new(Cell::new((0, 0)));
            let image_reads = Rc::new(Cell::new(0));
            #[cfg(feature = "source-window")]
            let selection_reads = Rc::new(Cell::new(0));
            let mut sys = alloc::boxed::Box::new(CountingSystem {
                inner: sys, calls: calls.clone(), image_reads: image_reads.clone(),
                #[cfg(feature = "source-window")]
                selection_reads: selection_reads.clone(),
            });
            let app = ExplorerApp::new("/home/user", sys.as_mut());
            Self { app, sys, ui: Ui::new(), calls, image_reads,
                #[cfg(feature = "source-window")]
                selection_reads,
            }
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
            let toolbar_width = cx.ui.views.files.bar;
            self.app.title_bar(&mut cx, Rect::new(180.0, 12.0, toolbar_width, 38.0));
            self.app.ui(&mut cx, Rect::new(25.0, 60.0, 860.0, 512.0));
            self.ui.end();
            requests
        }

        fn phone(&mut self, x:f32,y:f32,down:bool,elapsed:f64) -> Vec<Request> {
            self.ui.touch = true;
            self.ui.begin(&FrameInput {
                width:360,height:800,scale:1.,time:self.ui.now+elapsed,
                mouse:Some(Vec2::new(x,y)),buttons:crate::MouseButtons(if down {1} else {0}),
                ..Default::default()
            });
            self.ui.layer(1,self.ui.screen());
            let mut requests=Vec::new();
            let mut cx=AppCx{
                ui:&mut self.ui,sys:self.sys.as_mut(),settings:&mut Settings::default(),
                stats:&Stats::default(),requests:&mut requests,focused:true,wid:1,
            };
            self.app.title_bar(&mut cx,Rect::new(12.,54.,336.,42.));
            self.app.ui(&mut cx,Rect::new(0.,100.,360.,650.));
            self.ui.end();
            requests
        }

        fn replace(&mut self, text: &str) -> Vec<Request> {
            self.frame(&[(Key::Char('l'), true)], "", true);
            self.frame(&[(Key::Enter, false)], text, true)
        }
    }

    #[test]
    fn phone_tap_opens_on_release_hold_opens_a_menu_and_pan_cancels_tap() {
        let mut h=Harness::new();
        let root=h.app.path.clone();
        let first=join_path(&root,&h.app.entries[0].name);
        h.phone(68.,169.,false,1.);
        h.phone(68.,169.,true,0.1);
        assert_eq!(h.app.path,root);
        h.phone(68.,169.,false,0.1);
        assert_eq!(h.app.path,first);
        h.app.previous(false,h.sys.as_mut());
        h.phone(68.,169.,true,0.8);
        h.phone(68.,169.,true,0.52);
        assert!(h.ui.popup.is_some());
        h.phone(68.,169.,false,0.1);
        assert_eq!(h.app.path,root);
        assert_eq!(h.app.context.path(),Some(first.as_str()));
        let mut h=Harness::new();
        for i in 0..48 {h.sys.write_file(&format!("{root}/entry-{i}.txt"),b"").unwrap();}
        h.app.reload(h.sys.as_mut());
        h.phone(68.,169.,false,1.);
        h.phone(68.,169.,true,0.1);
        h.phone(68.,132.,true,0.08);
        h.phone(68.,116.,false,0.08);
        assert!(h.app.scroll>30.);
        assert_eq!(h.app.path,root);
        assert!(h.ui.popup.is_none());
        assert!(h.app.selected.is_none());
    }

    #[test]
    fn phone_places_button_uses_full_width_then_returns_to_files() {
        let mut h=Harness::new();
        h.phone(35.,72.,false,1.);
        h.phone(35.,72.,true,0.1);
        h.phone(35.,72.,false,0.1);
        assert!(h.app.browsing);
        h.phone(285.,153.,true,0.1);
        h.phone(285.,153.,false,0.1);
        assert!(!h.app.browsing);
        assert_eq!(h.app.path,"/home/user");
    }

    #[test]
    fn sorting_preserves_multiple_selection_anchor_and_thumbnail_without_io() {
        let mut h=Harness::new();
        let raw=include_bytes!("../../../../../assets/wallpapers/previews/alpine.png");
        h.sys.write_file("/home/user/a.png",raw).unwrap();
        h.app.reload(h.sys.as_mut());
        h.frame(&[],"",true);
        let photo=h.app.entries.iter().position(|e|e.name=="a.png").unwrap();
        let document=h.app.entries.iter().position(|e|e.name=="файл.txt").unwrap();
        assert!(h.app.thumbnails.get(photo).is_some());
        h.app.pick(document,false,false);
        h.app.pick(photo,true,false);
        let calls=h.calls.get();
        for order in [tools::Sort::Kind,tools::Sort::Size,tools::Sort::Name] {
            for descending in [true,false] {
                h.app.rearrange(order,descending);
                let active=h.app.selected.unwrap();
                assert_eq!(h.app.entries[active].name,"a.png");
                assert_eq!(h.app.anchor,Some(active));
                assert_eq!(h.app.picked.len(),2);
                assert!(h.app.thumbnails.get(active).is_some());
                h.frame(&[],"",true);
                assert_eq!(h.calls.get(),calls);
                assert_eq!(h.image_reads.get(),1);
            }
        }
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

    #[test]
    fn previews_only_read_visible_images_once_and_skip_input_frames() {
        let mut h = Harness::new();
        let dir = "/home/user/pictures";
        h.sys.mkdir(dir).unwrap();
        let photo = include_bytes!("../../../../../assets/wallpapers/previews/alpine.png");
        h.sys.write_file("/home/user/pictures/000.png", photo).unwrap();
        for i in 1..120 {
            h.sys.write_file(&format!("{dir}/{i:03}.PNG"), b"not png").unwrap();
        }
        h.app.go(dir, h.sys.as_mut());
        assert_eq!(h.image_reads.get(), 0);
        h.frame(&[(Key::Down, false)], "", true);
        assert_eq!(h.image_reads.get(), 0);
        h.frame(&[], "", true);
        assert_eq!(h.image_reads.get(), 1);
        assert!(h.app.thumbnails.get(0).is_some());
        for _ in 0..40 { h.frame(&[], "", true); }
        assert_eq!(h.image_reads.get(), 12, "3 columns, 4 visible rows including partial row");
        h.app.reveal("/home/user/pictures/119.PNG");
        h.frame(&[], "", true);
        assert!(h.app.scroll > 3000.0);
        assert_eq!(h.app.selected, Some(119));
        for _ in 0..20 { h.frame(&[], "", true); }
        assert_eq!(h.image_reads.get(), 24);
        h.sys.write_file("/home/user/pictures/119.PNG", photo).unwrap();
        h.frame(&[(Key::F(5), false)], "", true);
        h.frame(&[], "", true);
        assert_eq!(h.image_reads.get(), 25);
        assert!(h.app.thumbnails.get(119).is_some(), "selected preview wins after F5");
    }

    #[test]
    fn right_click_tag_menu_reaches_the_last_icon_and_persists_the_choice() {
        let mut h = Harness::new();
        let mut input = FrameInput {
            width: 900, height: 600, scale: 1.0, time: 1.0,
            mouse: Some(Vec2::new(65.0, 356.0)),
            buttons: crate::MouseButtons(crate::MouseButtons::RIGHT), ..Default::default()
        };
        h.draw(&input, true);
        let popup = h.ui.popup.as_ref().unwrap();
        assert_eq!(h.app.icon_target, Some(Tag::Work));
        assert_eq!(popup.items.len(), 32);
        assert_eq!(popup.items.len(),tags::ICONS.len());
        assert_eq!(popup.items.last().unwrap().icon,Some(Icon::IDownload));
        assert_eq!(popup.items[2].icon, Some(Icon::IStar));
        input.buttons = crate::MouseButtons(0);
        for key in [Key::End, Key::Enter] {
            input.time += 0.2;
            input.keys = alloc::vec![KeyEvent { key, mods: Modifiers::default(), down: true }];
            h.ui.begin(&input);
            h.ui.route_popup_keyboard();
            h.ui.end();
        }
        h.frame(&[], "", true);
        assert_eq!(h.app.tags.icon(Tag::Work), Icon::IDownload);
        let tags = Tags::decode(&h.sys.read_file(tags::FILE).unwrap());
        assert_eq!(tags.icon(Tag::Work), Icon::IDownload);
    }

    #[cfg(feature = "source-window")]
    #[test]
    fn finding_a_program_looks_it_up_only_when_the_selection_changes() {
        let mut h = Harness::new();
        h.sys.write_file("/home/user/weston-simple-shm", b"plain file").unwrap();
        h.app.reload(h.sys.as_mut());
        assert_eq!(h.selection_reads.get(), 0);
        assert!(h.frame(&[(Key::Char('f'), true)], "weston", true).is_empty());
        assert_eq!(h.selection_reads.get(), 1);
        assert!(h.frame(&[], "-simple", true).is_empty());
        for _ in 0..5 { assert!(h.frame(&[], "", true).is_empty()); }
        assert!(h.frame(&[], "-absent", true).is_empty());
        assert!(h.app.selected.is_none() && h.app.source.is_none());
        assert_eq!(h.selection_reads.get(), 1);
    }

    #[test]
    fn filename_search_wraps_uses_the_cached_listing_and_opens_only_a_match() {
        let mut h = Harness::new();
        h.sys.write_file("/home/user/второй ФАЙЛ.txt", b"two").unwrap();
        h.app.reload(h.sys.as_mut());
        h.calls.set((0, 0));
        h.frame(&[(Key::Char('f'), true)], "", true);
        h.frame(&[], "фаЙЛ", true);
        let first = h.app.selected.unwrap();
        assert!(h.app.entries[first].name.to_lowercase().contains("файл"));
        h.frame(&[(Key::Down, false)], "", true);
        assert_ne!(h.app.selected, Some(first));
        h.frame(&[(Key::Up, false)], "", true);
        assert_eq!(h.app.selected, Some(first));
        let opened = h.frame(&[(Key::Enter, false)], "", true);
        assert!(matches!(&opened[..], [Request::Open(AppKind::Editor, Some(p))] if p.contains("txt")));
        assert!(h.app.find.is_none());
        h.frame(&[(Key::Char('f'), true)], "nonexistent", true);
        assert!(h.app.selected.is_none());
        assert!(h.frame(&[(Key::Enter, false)], "", true).is_empty());
        h.frame(&[(Key::Escape, false)], "", true);
        assert!(h.app.find.is_none());
        assert_eq!(h.calls.get(), (0, 0));
    }
}
