use super::*;
use input::Editor;
use orbita_office::book::Address;
use orbita_sdk::sys::appearance::{Appearance, Language, Theme};
use orbita_sdk::view::CanvasKey;
use view::Hit;

fn action(e: &mut Editor, v: &View, f: FrameInput) {
    e.event(CanvasInput::Frame(f), v, Path::new("."), 1);
}

fn click(e: &mut Editor, v: &View, x: u16, y: u16) {
    action(e, v, FrameInput::Press { x, y });
    action(e, v, FrameInput::Release { x, y });
}

#[test]
fn three_editors_keep_their_own_history_in_both_languages() {
    for (language, theme) in [
        (Language::Russian, Theme::Dark),
        (Language::English, Theme::Light),
    ] {
        let mut v = View::new(Appearance { theme, language }).unwrap();
        let mut e = Editor::new(open(std::iter::empty()).unwrap());
        v.paint(&mut e.desk, "", None);
        assert_eq!(v.hit(330, 31), Some(Hit::Tab(1)));
        assert_eq!(v.hit(933, 31), Some(Hit::Save));
        assert_eq!(v.hit(72, 90), Some(Hit::Tool(0)));
        assert_eq!(v.hit(123, 183), Some(Hit::Text(0)));
        click(&mut e, &v, 72, 90);
        e.desk.edit().insert("Первый\nЗаголовок");
        v.paint(&mut e.desk, "", None);
        click(&mut e, &v, 330, 31);
        v.paint(&mut e.desk, "", None);
        assert_eq!(
            v.hit(285, 298),
            Some(Hit::Cell(Address { row: 3, column: 2 }))
        );
        click(&mut e, &v, 285, 298);
        e.desk.edit().insert("=6*7");
        click(&mut e, &v, 451, 31);
        assert_eq!(e.desk.active, 2);
        e.desk.edit().insert("План\nВводный слайд");
        v.paint(&mut e.desk, "", None);
        click(&mut e, &v, 326, 91);
        assert_eq!(e.desk.page().state.index, 1);
        e.desk.edit().insert("Второй");
        v.paint(&mut e.desk, "", None);
        click(&mut e, &v, 944, 91);
        assert!(e.desk.page().show);
        v.paint(&mut e.desk, "", None);
        assert_eq!(v.hit(933, 32), Some(Hit::Show));
        assert_eq!(v.hit(983, 15), Some(Hit::Exit));
        e.desk.edit().key(CanvasKey::Left, false, false);
        assert_eq!(e.desk.page().text(), "План\nВводный слайд");
        click(&mut e, &v, 983, 15);
        assert!(!e.desk.page().show);
        e.desk.switch(1);
        assert_eq!(e.desk.page().text(), "=6*7");
        e.desk.edit().revert(false);
        assert_eq!(e.desk.page().text(), "");
        assert!(!e.desk.changed(1));
        e.desk.switch(0);
        assert_eq!(e.desk.page().text(), "Первый\nЗаголовок");
        assert!(e.desk.changed(0) && e.desk.changed(2));
    }
}

#[test]
fn failed_draft_and_cancelled_press_cannot_trigger_another_action() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(open(["book".into()].into_iter()).unwrap());
    e.desk.edit().insert("=1+");
    v.paint(&mut e.desk, "", None);
    click(&mut e, &v, 451, 31);
    assert_eq!(e.desk.active, 1);
    assert_eq!(e.desk.page().draft.as_deref(), Some("=1+"));
    e.desk.edit().key(CanvasKey::Escape, false, false);
    action(&mut e, &v, FrameInput::Press { x: 451, y: 31 });
    action(&mut e, &v, FrameInput::Release { x: 203, y: 31 });
    assert_eq!(e.desk.active, 1);
    assert!(e.idle());
}

#[test]
fn pointer_selection_tracks_scalar_positions_and_cursor_follows_long_text() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(open(["text".into()].into_iter()).unwrap());
    e.desk.edit().insert("Маяк");
    v.paint(&mut e.desk, "", None);
    action(&mut e, &v, FrameInput::Press { x: 123, y: 182 });
    action(&mut e, &v, FrameInput::Move { x: 350, y: 182 });
    action(&mut e, &v, FrameInput::Release { x: 350, y: 182 });
    assert_eq!(e.desk.page().selection(), "Маяк");
    e.desk.edit().insert(&"Раздел\n".repeat(200));
    v.paint(&mut e.desk, "", None);
    assert!(e.desk.page().first_line > 170);
    e.desk.edit().key(CanvasKey::Home, true, false);
    v.paint(&mut e.desk, "", None);
    assert_eq!(e.desk.page().first_line, 0);
    assert_eq!(v.hit(123, 182), Some(Hit::Text(0)));
}

#[test]
fn opened_file_and_extra_argument_are_distinct_from_command_text() {
    assert!(open(["text".into(), "ignored".into()].into_iter()).is_err());
    assert_eq!(open(["slides".into()].into_iter()).unwrap().active, 2);
}
