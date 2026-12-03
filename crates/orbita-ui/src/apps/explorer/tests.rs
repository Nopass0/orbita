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
    use crate::{
        input::{FrameInput, KeyEvent, Modifiers},
        shell::{Settings, Stats}, system::DemoSystem, ui::Ui,
    };

    struct Harness {
        app: ExplorerApp,
        sys: alloc::boxed::Box<dyn SystemPort>,
        ui: Ui,
    }

    impl Harness {
        fn new() -> Self {
            let mut sys = DemoSystem::boxed();
            sys.mkdir("/home/user/Папка с пробелом/Вложенная").unwrap();
            sys.mkdir("/home/user/Буквально $тест").unwrap();
            sys.write_file("/home/user/файл.txt", b"unchanged").unwrap();
            let app = ExplorerApp::new("/home/user", sys.as_mut());
            Self { app, sys, ui: Ui::new() }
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
            self.ui.begin(&input);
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
