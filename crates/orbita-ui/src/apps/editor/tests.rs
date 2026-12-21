use super::*;
use crate::clipboard::{Clipboard, MAX_TEXT_BYTES, TextTooLarge};
use crate::input::{FrameInput, KeyEvent, Modifiers};
use crate::shell::{Settings, Stats};
use crate::system::NullSystem;
use crate::ui::Ui;

/// Sends real keyboard frame events through the app's focus/input path.
fn frame(editor: &mut EditorApp, sys: &mut dyn SystemPort, ui: &mut Ui,
    keys: &[(Key, Modifiers)], text: &str) {
    let input = FrameInput {
        width: 800, height: 600, scale: 1.0,
        time: ui.now + 0.1,
        keys: keys.iter().map(|&(key, mods)| KeyEvent { key, mods, down: true }).collect(),
        mods: keys.last().map_or_else(Modifiers::default, |p| p.1),
        text: String::from(text), ..FrameInput::default()
    };
    ui.begin(&input);
    editor.ui(&mut AppCx {
        ui, sys, settings: &mut Settings::default(), stats: &Stats::default(),
        requests: &mut Vec::new(), focused: true, wid: 1,
    }, Rect::new(20.0, 30.0, 720.0, 500.0));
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
    let shift = Modifiers { shift: true, ..Default::default() };
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Up, shift), (Key::Left, shift)], "");
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('c'), ctrl)], "");
    assert_eq!(ui.clipboard.text(), "я\nb🌕");
    assert_eq!(editor.lines.join("\n"), "aя\nb🌕z");
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('x'), ctrl)], "");
    assert_eq!(editor.lines.join("\n"), "az");
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('v'), ctrl)], "");
    assert_eq!(editor.lines.join("\n"), "aя\nb🌕z");

    frame(&mut editor, &mut sys, &mut ui, &[(Key::Char('a'), ctrl)], "");
    frame(&mut editor, &mut sys, &mut ui, &[], "Новый текст");
    assert_eq!(editor.lines.join("\n"), "Новый текст");
    assert_eq!(editor.selection(), None);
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
    e.backspace();
    exchange(&mut e, "splice\n1:1\nabc", "edited");
    e.backspace();
    exchange(&mut e, "splice\n0:2\nXabc", "edited");
    e.send_snapshot();
    exchange(&mut e, "commit", "saved\n/a");
    assert!(!e.dirty);
    e.delete();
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
    assert_eq!(editor.copy_selection(&mut clipboard, true), Err(TextTooLarge));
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
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    frame(&mut editor, sys.as_mut(), &mut ui, &[(Key::Char('s'), ctrl)], "x");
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
    let path1 = first.path.unwrap();
    let path2 = second.path.unwrap();
    assert_ne!(path1, path2);
    assert_eq!(sys.read_file(&path1).unwrap(), b"one");
    assert_eq!(sys.read_file(&path2).unwrap(), b"two");
}

#[test]
fn window_switch_chords_do_not_edit_the_document() {
    let mut sys = NullSystem;
    let mut ui = Ui::new();
    let mut editor = EditorApp::new(None, &mut sys);
    editor.insert("text");
    for mods in [
        Modifiers { alt: true, ..Default::default() },
        Modifiers { ctrl: true, ..Default::default() },
    ] {
        frame(&mut editor, &mut sys, &mut ui, &[(Key::Tab, mods)], "");
        assert_eq!(editor.lines.join("\n"), "text");
    }
    frame(&mut editor, &mut sys, &mut ui, &[(Key::Tab, Modifiers::default())], "");
    assert_eq!(editor.lines.join("\n"), "text    ");
}

#[test]
fn wheel_scroll_survives_idle_frames_until_caret_moves() {
    let mut editor = EditorApp::new(None, &mut NullSystem);
    editor.insert(&"first\n".repeat(50));
    editor.move_to((0, 0), false);
    let mut ui = Ui::new();
    ui.look.animations = false;
    let mut input = FrameInput {
        width: 720, height: 500, scale: 1.,
        mouse: Some(Vec2::new(150., 220.)), wheel: Vec2::new(0., 96.),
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
