use super::*;
use crate::clipboard::{Clipboard, MAX_TEXT_BYTES, TextTooLarge};
use crate::input::{FrameInput, KeyEvent, Modifiers};
use crate::shell::{Settings, Stats};
use crate::system::NullSystem;
use crate::ui::Ui;

/// Sends real keyboard frame events through the app's focus/input path.
fn frame(
    editor: &mut EditorApp,
    sys: &mut dyn SystemPort,
    ui: &mut Ui,
    keys: &[(Key, Modifiers)],
    text: &str,
) {
    let input = FrameInput {
        width: 800,
        height: 600,
        scale: 1.0,
        time: ui.now + 0.1,
        keys: keys
            .iter()
            .map(|&(key, mods)| KeyEvent {
                key,
                mods,
                down: true,
            })
            .collect(),
        mods: keys.last().map_or_else(Modifiers::default, |p| p.1),
        text: String::from(text),
        ..FrameInput::default()
    };
    ui.begin(&input);
    editor.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 1,
        },
        Rect::new(20.0, 30.0, 720.0, 500.0),
    );
    ui.end();
}

/// Model and focus path preserve UTF-8 and join the two ends of a cut.
#[test]
fn frames_shift_select_copy_cut_paste_and_replace_all() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    editor.insert("aя\r\nb🌕z");
    assert_eq!(editor.lines.join("\n"), "aя\nb🌕z");
    editor.move_to((1, 2), false);
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Up, shift), (Key::Left, shift)],
        "",
    );
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('c'), ctrl)],
        "",
    );
    assert_eq!(ui.clipboard.text(), "я\nb🌕");
    assert_eq!(editor.lines.join("\n"), "aя\nb🌕z");
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('x'), ctrl)],
        "",
    );
    assert_eq!(editor.lines.join("\n"), "az");
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('v'), ctrl)],
        "",
    );
    assert_eq!(editor.lines.join("\n"), "aя\nb🌕z");

    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('a'), ctrl)],
        "",
    );
    frame(&mut editor, &mut sys, &mut ui, &[], "Новый текст");
    assert_eq!(editor.lines.join("\n"), "Новый текст");
    assert_eq!(editor.selection(), None);
}

/// An overflowing cut keeps text, selection and the existing clipboard.
#[test]
fn refused_cut_does_not_destroy_data() {
    let mut sys = NullSystem;
    let mut editor = EditorApp::new(None, &mut sys);
    let payload = "я".repeat(MAX_TEXT_BYTES / 2 + 1);
    editor.insert(&payload);
    editor.anchor = Some((0, 0));
    let selection = editor.selection();
    let mut clipboard = Clipboard::default();
    clipboard.set_text("previous").unwrap();
    assert_eq!(
        editor.copy_selection(&mut clipboard, true),
        Err(TextTooLarge)
    );
    assert_eq!(clipboard.text(), "previous");
    assert_eq!(editor.lines[0], payload);
    assert_eq!(editor.selection(), selection);
}

/// Loading and pasting Windows lines does not insert blank lines or lose CRLF.
#[cfg(feature = "system")]
#[test]
fn crlf_roundtrip_and_save_in_same_frame() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/editor-crlf.txt";
    sys.write_file(path, b"alpha\r\nbeta\r\n").unwrap();
    let mut editor = EditorApp::new(Some(path), sys.as_mut());
    assert_eq!(editor.lines.len(), 3);
    editor.move_to((1, 0), false);
    editor.insert("extra\r\n");
    let mut ui = Ui::new();
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    frame(
        &mut editor,
        sys.as_mut(),
        &mut ui,
        &[(Key::Char('s'), ctrl)],
        "x",
    );
    assert_eq!(sys.read_file(path).unwrap(), b"alpha\r\nextra\r\nxbeta\r\n");
    assert!(!editor.dirty);
}

/// Refuse editing or saving invalid UTF-8 to avoid replacing binary data.
#[cfg(feature = "system")]
#[test]
fn binary_file_stays_unchanged() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/asset.bin";
    let bytes = [0, 0xff, 0x44];
    sys.write_file(path, &bytes).unwrap();
    let mut editor = EditorApp::new(Some(path), sys.as_mut());
    assert!(editor.read_only);
    editor.insert("overwrite");
    assert_eq!(editor.lines.join("\n"), "");
    assert!(editor.save_document(sys.as_mut()).is_err());
    assert_eq!(sys.read_file(path).unwrap(), bytes);
}

/// Two distinct unnamed documents never replace each other.
#[cfg(feature = "system")]
#[test]
fn first_save_chooses_an_unused_unnamed_path() {
    let mut sys = crate::system::DemoSystem::boxed();
    let mut first = EditorApp::new(None, sys.as_mut());
    let mut second = EditorApp::new(None, sys.as_mut());
    first.insert("one");
    second.insert("two");
    first.save_document(sys.as_mut()).unwrap();
    second.save_document(sys.as_mut()).unwrap();
    let path1 = first.path.as_ref().unwrap();
    let path2 = second.path.as_ref().unwrap();
    assert_ne!(path1, path2);
    assert_eq!(sys.read_file(path1).unwrap(), b"one");
    assert_eq!(sys.read_file(path2).unwrap(), b"two");
}

#[test]
fn window_switch_chords_do_not_edit_the_document() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    editor.insert("text");
    for mods in [
        Modifiers {
            alt: true,
            ..Default::default()
        },
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    ] {
        frame(&mut editor, &mut sys, &mut ui, &[(Key::Tab, mods)], "");
        assert_eq!(editor.lines.join("\n"), "text");
    }
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Tab, Modifiers::default())],
        "",
    );
    assert_eq!(editor.lines.join("\n"), "text    ");
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }
}

#[test]
fn navigation_preserves_unsaved_tabs_selection_and_display_position() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    editor.insert(&"орбита\n".repeat(70));
    editor.move_to((2, 4), false);
    editor.anchor = Some((1, 0));
    editor.scroll = 22.0;
    editor.reveal_cursor = false;
    for _ in 0..7 {
        frame(
            &mut editor,
            &mut sys,
            &mut ui,
            &[(Key::Char('t'), ctrl())],
            "",
        );
    }
    assert_eq!(editor.tabs.len(), 8);
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Tab, ctrl())],
        "другой",
    );
    assert_eq!(editor.active, 0);
    assert_eq!(editor.cur, (2, 4));
    assert_eq!(editor.anchor, Some((1, 0)));
    assert_eq!(editor.scroll, 22.0);
    assert!(editor.title_in(Language::English).contains("Untitled 1 •"));
    let reverse = Modifiers {
        shift: true,
        ..ctrl()
    };
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Tab, reverse)], "");
    assert_eq!(editor.active, 7);
    assert_eq!(editor.lines[0], "другой");
    assert_eq!(editor.anchor, None);
}

#[test]
fn dirty_close_keeps_failed_save_retries_and_cancel_local_to_tab() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('n'), ctrl())],
        "",
    );
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('w'), ctrl())],
        "не потерять",
    );
    assert!(matches!(
        editor.prompt,
        Some(Prompt::Close { window: false })
    ));
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Enter, Modifiers::default())],
        "blocked",
    );
    assert!(editor.dirty);
    assert!(editor.message.is_some());
    assert_eq!(editor.path, None);
    assert!(editor.prompt.is_some());
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Escape, Modifiers::default())],
        "",
    );
    assert!(editor.prompt.is_none());
    assert_eq!(editor.tabs.len(), 2);
    assert_eq!(editor.lines[0], "не потерять");
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('w'), ctrl())],
        "",
    );
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Char('d'), ctrl())],
        "",
    );
    assert_eq!(editor.tabs.len(), 1);
    assert_eq!(editor.active, 0);
    assert!(!editor.dirty);
}

#[cfg(feature = "system")]
#[test]
fn save_as_preserves_source_refuses_conflicts_and_reopens_utf8() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/original.txt";
    let copy = "/home/user/копия.txt";
    let existing = "/home/user/existing.txt";
    sys.write_file(path, b"one\r\ntwo").unwrap();
    sys.write_file(existing, b"keep").unwrap();
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(Some(path), sys.as_mut());
    editor.insert("новая ");
    let save_as = Modifiers {
        shift: true,
        ..ctrl()
    };
    frame(
        &mut editor,
        sys.as_mut(),
        &mut ui,
        &[(Key::Char('s'), save_as)],
        "",
    );
    let enter = (Key::Enter, Modifiers::default());
    for blocked in [
        "existing.txt",
        "../outside.txt",
        "/missing/copy.txt",
        ".hidden",
    ] {
        frame(
            &mut editor,
            sys.as_mut(),
            &mut ui,
            &[(Key::Char('a'), ctrl()), enter],
            blocked,
        );
        assert!(editor.prompt.is_some());
        assert_eq!(editor.path.as_deref(), Some(path));
        assert!(editor.dirty);
        assert_eq!(sys.read_file(existing).unwrap(), b"keep");
    }
    frame(
        &mut editor,
        sys.as_mut(),
        &mut ui,
        &[(Key::Char('a'), ctrl()), enter],
        "копия.txt",
    );
    assert!(editor.prompt.is_none());
    assert!(!editor.dirty);
    assert_eq!(editor.path.as_deref(), Some(copy));
    assert_eq!(sys.read_file(copy).unwrap(), "новая one\r\ntwo".as_bytes());
    assert_eq!(sys.read_file(path).unwrap(), b"one\r\ntwo");
    editor.insert("!");
    for target in [path, copy] {
        frame(
            &mut editor,
            sys.as_mut(),
            &mut ui,
            &[(Key::Char('o'), ctrl())],
            "",
        );
        frame(&mut editor, sys.as_mut(), &mut ui, &[enter], target);
        assert_eq!(editor.path.as_deref(), Some(target));
    }
    assert_eq!(editor.tabs.len(), 2);
    assert!(editor.dirty);
    assert_eq!(editor.lines[0], "новая !one");
}

#[cfg(feature = "system")]
#[test]
fn shell_reuses_editor_focus_and_prompts_for_each_dirty_tab() {
    use crate::Desktop;
    use crate::apps::{App, AppKind};

    let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let files = desktop.open(AppKind::Files, None);
    let first = "/home/user/a.txt";
    let second = "/home/user/b.txt";
    let id = desktop.open(AppKind::Editor, Some(first));
    let send = |d: &mut Desktop, key, mods, text: &str| {
        d.frame(&FrameInput {
            width: 1280,
            height: 800,
            scale: 1.0,
            time: d.ui.now + 0.25,
            keys: vec![KeyEvent {
                key,
                mods,
                down: true,
            }],
            text: String::from(text),
            ..Default::default()
        });
    };
    send(
        &mut desktop,
        Key::Char('a'),
        Modifiers::default(),
        "draft a",
    );
    desktop.set_minimized(id, true);
    assert_eq!(desktop.open(AppKind::Editor, Some(second)), id);
    send(&mut desktop, Key::Tab, ctrl(), "draft b");
    assert_eq!(desktop.windows.len(), 2);
    assert_eq!(desktop.focused, Some(id));
    assert_eq!(desktop.windows[1].app.session_arg().as_deref(), Some(first));
    send(&mut desktop, Key::Char('w'), ctrl(), "");
    let App::Editor(editor) = &desktop.windows[1].app else {
        panic!("editor lost focus");
    };
    assert!(matches!(
        editor.prompt,
        Some(Prompt::Close { window: false })
    ));
    send(&mut desktop, Key::Escape, Modifiers::default(), "");
    send(
        &mut desktop,
        Key::Tab,
        Modifiers {
            alt: true,
            ..Default::default()
        },
        "",
    );
    assert_eq!(desktop.focused, Some(files));
    desktop.close(id);
    assert_eq!(desktop.focused, Some(id));
    send(&mut desktop, Key::Enter, Modifiers::default(), "");
    assert_eq!(desktop.sys.read_file(first).unwrap(), b"draft a");
    let App::Editor(editor) = &desktop.windows[1].app else {
        panic!("editor lost focus");
    };
    assert_eq!(editor.path.as_deref(), Some(second));
    assert!(matches!(
        editor.prompt,
        Some(Prompt::Close { window: true })
    ));
    send(&mut desktop, Key::Char('d'), ctrl(), "");
    assert!(desktop.sys.read_file(second).is_err());
    assert_eq!(desktop.focused, Some(files));
    assert!(desktop.windows.iter().all(|w| w.id != id || w.closing));
}

#[test]
fn pointer_can_create_switch_and_close_a_background_tab_in_both_themes() {
    use crate::Vec2;
    use crate::input::MouseButtons;
    for theme in [crate::tokens::LIGHT, crate::tokens::DARK] {
        let mut sys = NullSystem;
        let mut ui = Ui::new();
        ui.theme = theme;
        ui.look.animations = false;
        let mut editor = EditorApp::new(None, &mut sys);
        editor.insert("keep");
        let mut click = |editor: &mut EditorApp, x| {
            for buttons in [MouseButtons(MouseButtons::LEFT), MouseButtons(0)] {
                ui.begin(&FrameInput {
                    width: 800,
                    height: 600,
                    scale: 1.0,
                    time: ui.now + 0.1,
                    buttons,
                    mouse: Some(Vec2::new(x, 46.0)),
                    ..Default::default()
                });
                editor.ui(
                    &mut AppCx {
                        ui: &mut ui,
                        sys: &mut sys,
                        settings: &mut Settings::default(),
                        stats: &Stats::default(),
                        requests: &mut Vec::new(),
                        focused: true,
                        wid: 1,
                    },
                    Rect::new(20.0, 30.0, 720.0, 500.0),
                );
                ui.end();
            }
        };
        click(&mut editor, 240.0); // plus
        assert_eq!(editor.tabs.len(), 2);
        assert_eq!(editor.active, 1);
        click(&mut editor, 100.0); // first tab
        assert_eq!(editor.lines[0], "keep");
        click(&mut editor, 397.0); // close second tab
        assert_eq!(editor.tabs.len(), 1);
        assert!(editor.dirty);
        assert_eq!(editor.lines[0], "keep");
    }
}

#[test]
fn long_mixed_unicode_line_tracks_the_caret_without_layout_of_invisible_text() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    frame(&mut editor, &mut sys, &mut ui, &[], &"т🌛".repeat(4000));
    assert!(editor.first_column > 7900);
    assert!(ui.p.instance_count() < 512);
    frame(
        &mut editor,
        &mut sys,
        &mut ui,
        &[(Key::Home, Modifiers::default())],
        "",
    );
    assert_eq!(editor.first_column, 0);
    assert_eq!(editor.cur, (0, 0));
}

#[cfg(feature = "system")]
#[test]
fn undo_redo_replacements_track_the_saved_revision_and_branches() {
    let mut sys = crate::system::DemoSystem::boxed();
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, sys.as_mut());
    editor.insert("αя\n🌕z");
    editor.save_document(sys.as_mut()).unwrap();
    editor.move_to((1, 1), false);
    editor.anchor = Some((0, 1));
    editor.insert("тест");
    assert_eq!(editor.lines[0], "αтестz");
    frame(
        &mut editor,
        sys.as_mut(),
        &mut ui,
        &[(Key::Char('z'), ctrl())],
        "",
    );
    assert_eq!(editor.lines.join("\n"), "αя\n🌕z");
    assert!(!editor.dirty);
    frame(
        &mut editor,
        sys.as_mut(),
        &mut ui,
        &[(Key::Char('y'), ctrl())],
        "",
    );
    assert_eq!(editor.lines[0], "αтестz");
    assert!(editor.dirty);
    editor.undo();
    editor.undo();
    editor.insert("new");
    editor.redo();
    assert_eq!(editor.lines[0], "new");
    assert!(editor.dirty);
    editor.open_tab(None, sys.as_mut());
    editor.undo();
    assert_eq!(editor.lines[0], "");
    editor.cycle(false);
    assert_eq!(editor.lines[0], "new");
}

#[test]
fn undo_line_joins_and_memory_limits() {
    let mut editor = EditorApp::new(None, &mut NullSystem);
    editor.insert("αя\n🌕z");
    for backward in [true, false] {
        editor.move_to(if backward { (1, 0) } else { (0, 2) }, false);
        editor.erase(backward);
        assert_eq!(editor.lines[0], "αя🌕z");
        editor.undo();
        assert_eq!(editor.lines.join("\n"), "αя\n🌕z");
    }
    editor.move_to((0, 0), false);
    editor.insert(&"x".repeat(256 * 1024 + 1));
    editor.undo();
    assert!(editor.lines[0].len() > 256 * 1024);
    editor.insert("y");
    editor.undo();
    assert!(editor.lines[0].ends_with("xαя"));
}

#[cfg(feature = "system")]
#[test]
fn a_new_named_document_never_overwrites_a_later_creation() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/draft.txt";
    let mut editor = EditorApp::new(Some(path), sys.as_mut());
    editor.insert("draft");
    sys.write_file(path, b"created elsewhere").unwrap();
    assert!(editor.save_document(sys.as_mut()).is_err());
    assert!(editor.dirty);
    assert_eq!(sys.read_file(path).unwrap(), b"created elsewhere");
}

#[cfg(feature = "system")]
#[test]
fn utf8_bom_is_not_editable_and_external_changes_are_never_overwritten() {
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/notes.txt";
    sys.write_file(path, "\u{feff}строка\r\n".as_bytes())
        .unwrap();
    let mut app = EditorApp::new(Some(path), sys.as_mut());
    assert_eq!(app.lines[0], "строка");
    app.insert("1 ");
    app.save_document(sys.as_mut()).unwrap();
    assert_eq!(
        sys.read_file(path).unwrap(),
        "\u{feff}1 строка\r\n".as_bytes()
    );
    app.insert("2");
    sys.write_file(path, "\u{feff}9 строка\r\n".as_bytes())
        .unwrap();
    assert!(app.save_document(sys.as_mut()).is_err());
    assert_eq!(
        sys.read_file(path).unwrap(),
        "\u{feff}9 строка\r\n".as_bytes()
    );
    assert!(app.dirty);
    app.write_to(sys.as_mut(), "/home/user/new.txt".into())
        .unwrap();
    assert_eq!(
        sys.read_file("/home/user/new.txt").unwrap(),
        "\u{feff}1 2строка\r\n".as_bytes()
    );
}

#[test]
fn real_fields_own_text_and_keep_the_document_until_explicit_replace() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    editor.insert("Луна и луна\nЗемля");
    let mut send = |a: &mut EditorApp, key: Key, mods: Modifiers, txt: &str| {
        frame(a, &mut sys, &mut ui, &[(key, mods)], txt)
    };
    let plain = Modifiers::default();
    send(&mut editor, Key::Char('h'), ctrl(), "");
    send(&mut editor, Key::Char('l'), plain, "луна");
    assert_eq!(editor.search.current(&editor), Some(0));
    send(&mut editor, Key::F(3), plain, "");
    assert_eq!(editor.search.current(&editor), Some(1));
    send(&mut editor, Key::Tab, plain, "");
    send(&mut editor, Key::Char('x'), plain, "Марс");
    assert_eq!(editor.lines[0], "Луна и луна");
    send(&mut editor, Key::Enter, plain, "");
    assert_eq!(editor.lines[0], "Луна и Марс");
    send(&mut editor, Key::Escape, plain, "");
    send(&mut editor, Key::Char('z'), ctrl(), "");
    assert_eq!(editor.lines[0], "Луна и луна");
    send(&mut editor, Key::Char('g'), ctrl(), "");
    send(&mut editor, Key::Char('2'), plain, "2");
    send(&mut editor, Key::Enter, plain, "");
    assert_eq!(editor.cur, (1, 0));
    assert!(editor.search.mode.is_none());
    send(&mut editor, Key::Char('='), ctrl(), "");
    assert_eq!(editor.prefs.zoom, 10);
    send(&mut editor, Key::Char('0'), ctrl(), "");
    assert_eq!(editor.prefs.zoom, 0);
    send(
        &mut editor,
        Key::Char('z'),
        Modifiers { alt: true, ..plain },
        "",
    );
    assert_eq!(editor.prefs.wrap, Some(true));
}

#[test]
fn wrapped_navigation_is_lossless_and_double_tap_targets_unicode_words() {
    let mut app = EditorApp::new(None, &mut NullSystem);
    app.insert("Орбита и звёзды\nСтрока два");
    let d = &mut *app;
    d.flow.configure(&d.lines, 7);
    d.move_to((0, 2), false);
    d.navigate_view(Key::Down, false, false, 6);
    assert_eq!(d.cur, (0, 8));
    d.navigate_view(Key::Down, false, false, 6);
    assert_eq!(d.cur, (0, 11));
    d.select_word(0, 10);
    assert_eq!(d.selected_text(64).unwrap(), "звёзды");
    d.navigate_view(Key::Left, false, true, 6);
    assert_eq!(d.cur, (0, 9));
    d.navigate_view(Key::Right, true, true, 6);
    assert_eq!(d.selected_text(64).unwrap(), "звёзды");
    assert_eq!(d.lines.len(), 2);
}

#[test]
fn process_commits_acknowledged_rows_and_resends_after_a_rejected_delta() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut e = EditorApp::connect(Some("/a"), &mut sys).unwrap();
    let mut exchange = |e: &mut EditorApp, request: &str, reply: &str| {
        let remote = e.remote.as_mut().unwrap();
        assert_eq!(remote.take().unwrap(), request.as_bytes());
        remote.reply(reply.as_bytes().to_vec());
        frame(e, &mut sys, &mut ui, &[], "");
    };
    exchange(&mut e, "load\n/a", "loaded\nabc\n");
    e.insert("X\nЯ");
    exchange(&mut e, "splice\n0:1\nX\nЯabc", "edited");
    e.erase(true);
    exchange(&mut e, "splice\n1:1\nabc", "edited");
    e.erase(true);
    exchange(&mut e, "splice\n0:2\nXabc", "edited");
    e.send_snapshot();
    exchange(&mut e, "commit", "saved\n/a");
    assert!(!e.dirty);
    e.erase(false);
    exchange(&mut e, "splice\n0:1\nXbc", "resync");
    e.send_snapshot();
    exchange(&mut e, "save\nXbc\n", "saved\n/a");
    assert!(!e.dirty);
}

#[test]
fn process_preserves_input_while_loading_and_defers_a_second_save() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::connect(Some("/a"), &mut sys).unwrap();
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let take = |e: &mut EditorApp| String::from_utf8(e.remote.as_mut().unwrap().take().unwrap()).unwrap();
    assert_eq!(take(&mut editor), "load\n/a");
    frame(&mut editor, &mut sys, &mut ui, &[], "Я");
    editor.remote.as_mut().unwrap().reply("loaded\n!".as_bytes().to_vec());
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('s'), ctrl)], "");
    assert_eq!(take(&mut editor), "splice\n0:1\nЯ!");
    editor.remote.as_mut().unwrap().reply(b"edited".to_vec());
    frame(&mut editor, &mut sys, &mut ui, &[], "");
    assert_eq!(take(&mut editor), "save\nЯ!");
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('s'), ctrl)], "зыки");
    editor.remote.as_mut().unwrap().reply(b"saved\n/a".to_vec());
    frame(&mut editor, &mut sys, &mut ui, &[], "");
    assert!(editor.dirty);
    assert_eq!(take(&mut editor), "save\nЯзыки!");
    editor.remote.as_mut().unwrap().reply(b"saved\n/a".to_vec());
    frame(&mut editor, &mut sys, &mut ui, &[], "");
    assert!(!editor.dirty);
}

#[cfg(feature = "system")]
fn workspace_frame(d: &mut crate::Desktop, keys: &[(Key, Modifiers)], text: &str) {
    d.frame(&FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        time: d.ui.now + 0.2,
        keys: keys.iter().map(|&(key, mods)| KeyEvent { key, mods, down: true }).collect(),
        text: text.into(),
        ..Default::default()
    });
}

#[cfg(feature = "system")]
fn workspace_reply(d: &mut crate::Desktop, editor: u64, request: &str, response: &str) {
    let w = d.windows.iter_mut().find(|w| w.id == editor).unwrap();
    let endpoint = w.app.endpoint_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), request.as_bytes());
    endpoint.reply(response.as_bytes().to_vec());
}

#[cfg(feature = "system")]
#[test]
fn workspace_close_waits_for_save_and_keeps_the_newly_focused_window() {
    use crate::Desktop;
    use crate::apps::{App, AppKind};

    let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let editor = desktop.mount_workspace(8, "editor", Some("/a")).unwrap();
    workspace_reply(&mut desktop, editor, "load\n/a", "loaded\n");
    workspace_frame(&mut desktop, &[(Key::Char('w'), ctrl())], "draft");
    let App::Editor(app) = &desktop.windows[0].app else { panic!("editor") };
    assert!(matches!(app.prompt, Some(Prompt::Close { window: true })));
    assert!(app.dirty);
    workspace_reply(&mut desktop, editor, "splice\n0:1\ndraft", "edited");
    workspace_frame(&mut desktop, &[(Key::Enter, Modifiers::default())], "");
    assert!(!desktop.windows[0].closing);
    let other = desktop.open(AppKind::Calculator, None);
    workspace_reply(&mut desktop, editor, "commit", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    assert_eq!(desktop.focused, Some(other));
    assert!(desktop.windows.iter().any(|w| w.id == other && !w.closing));
    assert!(!desktop.windows.iter().any(|w| w.id == editor && !w.closing));
}

#[cfg(feature = "system")]
#[test]
fn workspace_early_save_then_close_needs_only_one_write_and_no_confirmation() {
    let mut desktop = crate::Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let editor = desktop.mount_workspace(8, "editor", Some("/a")).unwrap();
    // Both shortcuts and the text arrive before the first load reply.
    workspace_frame(&mut desktop, &[
        (Key::End, Modifiers::default()),
        (Key::Char('s'), ctrl()),
        (Key::Char('w'), ctrl()),
    ], "saved");
    workspace_reply(&mut desktop, editor, "load\n/a", "loaded\nseed");
    workspace_frame(&mut desktop, &[], "");
    workspace_reply(&mut desktop, editor, "splice\n0:1\nseedsaved", "edited");
    workspace_frame(&mut desktop, &[], "");
    assert!(!desktop.windows[0].closing);
    workspace_reply(&mut desktop, editor, "save\nseedsaved", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    if let Some(window) = desktop.windows.iter_mut().find(|w| w.id == editor) {
        assert!(window.closing);
        assert!(window.app.endpoint_mut().unwrap().idle());
    }
}

#[cfg(feature = "system")]
#[test]
fn workspace_close_waits_for_the_last_requested_save_even_at_the_same_revision() {
    let mut desktop = crate::Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let editor = desktop.mount_workspace(8, "editor", Some("/a")).unwrap();
    workspace_reply(&mut desktop, editor, "load\n/a", "loaded\n");
    workspace_frame(&mut desktop, &[(Key::Char('s'), ctrl())], "draft");
    workspace_reply(&mut desktop, editor, "splice\n0:1\ndraft", "edited");
    workspace_frame(&mut desktop, &[(Key::Char('s'), ctrl()), (Key::Char('w'), ctrl())], "");
    workspace_reply(&mut desktop, editor, "save\ndraft", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    assert!(!desktop.windows[0].closing);
    workspace_reply(&mut desktop, editor, "commit", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    assert!(!desktop.windows.iter().any(|w| w.id == editor && !w.closing));
}

#[cfg(feature = "system")]
#[test]
fn workspace_queued_save_excludes_edits_after_the_last_shortcut() {
    let mut desktop = crate::Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let editor = desktop.mount_workspace(8, "editor", Some("/a")).unwrap();
    workspace_reply(&mut desktop, editor, "load\n/a", "loaded\n");
    workspace_frame(&mut desktop, &[(Key::Char('s'), ctrl())], "one");
    workspace_reply(&mut desktop, editor, "splice\n0:1\none", "edited");
    workspace_frame(&mut desktop, &[(Key::Char('s'), ctrl())], " two");
    workspace_frame(&mut desktop, &[(Key::Char('w'), ctrl())], " three");
    workspace_reply(&mut desktop, editor, "save\none", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    workspace_reply(&mut desktop, editor, "save\none two", "saved\n/a");
    workspace_frame(&mut desktop, &[], "");
    let window = &desktop.windows[0];
    assert!(!window.closing);
    let crate::apps::App::Editor(app) = &window.app else { panic!("editor") };
    assert_eq!(app.lines[0], "one two three");
    assert!(app.dirty && matches!(app.prompt, Some(Prompt::Close { window: true })));
}

#[cfg(feature = "system")]
#[test]
fn workspace_late_save_cannot_close_over_new_edits_cancel_or_failure() {
    for (later, cancel, response) in [
        ("!", false, "saved\n/a"),
        ("", true, "saved\n/a"),
        ("", false, "error\ndisk full"),
        ("", false, "saved\n/other"),
    ] {
        let mut desktop = crate::Desktop::new(crate::system::DemoSystem::boxed());
        desktop.settings.look.animations = false;
        let editor = desktop.mount_workspace(8, "editor", Some("/a")).unwrap();
        workspace_frame(&mut desktop, &[(Key::Char('s'), ctrl())], "draft");
        workspace_frame(&mut desktop, &[(Key::Char('w'), ctrl())], later);
        workspace_reply(&mut desktop, editor, "load\n/a", "loaded\n");
        workspace_frame(&mut desktop, &[], "");
        workspace_reply(&mut desktop, editor, "splice\n0:1\ndraft", "edited");
        workspace_frame(&mut desktop, &[], "");
        workspace_reply(&mut desktop, editor, "save\ndraft", response);
        // A duplicate success must not supersede a failed or mismatched reply.
        desktop.windows[0].app.endpoint_mut().unwrap().reply(b"saved\n/a".to_vec());
        let escape = [(Key::Escape, Modifiers::default())];
        workspace_frame(&mut desktop, if cancel { &escape } else { &[] }, "");
        workspace_frame(&mut desktop, &[], "");
        let window = desktop.windows.iter().find(|w| w.id == editor).unwrap();
        assert!(!window.closing);
        let crate::apps::App::Editor(app) = &window.app else { panic!("editor") };
        assert_eq!(app.path.as_deref(), Some("/a"));
        assert_eq!(app.lines[0], format!("draft{later}"));
        assert_eq!(app.dirty, !cancel);
        assert_eq!(app.prompt.is_none(), cancel);
    }
}

#[test]
fn wheel_scroll_survives_idle_frames_until_caret_moves() {
    let mut editor = EditorApp::hosted(None, &mut NullSystem);
    editor.insert(&"first\n".repeat(50));
    editor.move_to((0, 0), false);
    let mut ui = Ui::new();
    ui.look.animations = false;
    let mut input = FrameInput {
        width: 720, height: 500, scale: 1.,
        mouse: Some(crate::Vec2::new(150., 220.)), wheel: crate::Vec2::new(0., 96.),
        ..FrameInput::default()
    };
    for _ in 0..2 {
        ui.begin(&input);
        editor.ui(&mut AppCx {
            ui: &mut ui, sys: &mut NullSystem, settings: &mut Settings::default(),
            stats: &Stats::default(), requests: &mut Vec::new(), focused: true, wid: 1,
        }, Rect::new(0., 0., 720., 500.));
        ui.end();
        assert_eq!(editor.scroll, 96.);
        input.wheel.y = 0.;
    }
    frame(&mut editor, &mut NullSystem, &mut ui, &[(Key::Down, Modifiers::default())], "");
    assert_eq!(editor.scroll, 22.);
}

#[test]
fn share_text_emits_only_the_selected_line_without_mutating_clipboard_or_disclosing_logs() {
    let mut sys = NullSystem;
    let mut editor = EditorApp::new(None, &mut sys);
    let mut ui = Ui::new();
    ui.clipboard.set_text("private").unwrap();
    let mut requests = Vec::new();
    let mut settings = Settings::default();
    let stats = Stats::default();
    let mut cx = AppCx {
        ui: &mut ui,
        sys: &mut sys,
        settings: &mut settings,
        stats: &stats,
        requests: &mut requests,
        focused: true,
        wid: 1,
    };
    editor.insert("start привет 🪐 end");
    assert!(!editor.enabled("share-text"));
    editor.anchor = Some((0, 6));
    editor.cur = (0, 14);
    assert!(editor.enabled("share-text"));
    cx.focused = false;
    editor.command(&mut cx, "share-text");
    assert!(cx.requests.is_empty());
    cx.focused = true;
    cx.ui.input.keys.push(KeyEvent {
        key: Key::Char('e'),
        mods: ctrl(),
        down: true,
    });
    editor.keyboard(&mut cx);
    let [Request::ShareText(value)] = cx.requests.as_slice() else {
        panic!()
    };
    assert_eq!(value.as_str(), "привет 🪐");
    assert!(!alloc::format!("{value:?}").contains("привет"));
    assert_eq!(cx.ui.clipboard.text(), "private");
    editor.command(&mut cx, "select");
    editor.insert("first\nsecond");
    editor.command(&mut cx, "select");
    editor.command(&mut cx, "share-text");
    assert_eq!(cx.requests.len(), 1);
    assert!(editor.message.is_some());
}
