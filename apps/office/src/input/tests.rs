use super::*;
use orbita_office::book::Address;
use orbita_sdk::sys::appearance::Appearance;

fn send(editor: &mut Editor, view: &View, input: CanvasInput) {
    editor.event(input, view, Path::new("."), 1);
}

#[test]
fn formula_keeps_text_that_arrives_before_cell_release() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    let cell = Address { row: 3, column: 3 };
    e.desk.edit().pick_cell(cell);
    v.paint(&mut e.desk, "", None);
    send(&mut e, &v, CanvasInput::Text('='));
    let (x, y) = (409, 263);
    assert!(matches!(v.hit(x, y), Some(Hit::Cell(at)) if at != cell));
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Press { x, y }));
    assert!(!e.idle());
    send(&mut e, &v, CanvasInput::Text('B'));
    assert!(e.idle());
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Release { x, y }));
    for c in "1<B2".chars() {
        send(&mut e, &v, CanvasInput::Text(c));
    }
    assert_eq!(e.desk.page().state.cell, cell);
    assert!(e.desk.edit().commit());
    assert_eq!(e.desk.page().text(), "=B1<B2");

    v.paint(&mut e.desk, "", None);
    let Some(Hit::Cell(next)) = v.hit(x, y) else {
        panic!()
    };
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Press { x, y }));
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Release { x, y }));
    assert_ne!(cell, next);
    assert_eq!(e.desk.page().state.cell, next);
}

#[test]
fn enter_cancels_an_unreleased_tab_and_keeps_the_active_editor() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    v.paint(&mut e.desk, "", None);
    let (x, y) = (451, 31);
    assert_eq!(v.hit(x, y), Some(Hit::Tab(2)));
    send(&mut e, &v, CanvasInput::Text('7'));
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Press { x, y }));
    assert!(!e.idle());
    send(
        &mut e,
        &v,
        CanvasInput::Key {
            key: CanvasKey::Enter,
            ctrl: false,
            shift: false,
        },
    );
    send(&mut e, &v, CanvasInput::Frame(FrameInput::Release { x, y }));
    assert!(e.idle());
    assert_eq!(e.desk.active, 1);
    assert_eq!(e.desk.page().state.cell, Address { row: 2, column: 1 });
    e.desk.edit().pick_cell(Address { row: 1, column: 1 });
    assert_eq!(e.desk.page().text(), "7");
}

#[test]
fn typing_ends_drag_at_the_last_selection_and_ignores_stale_release() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["text".into()].into_iter()).unwrap());
    e.desk.edit().insert("Маяк");
    v.paint(&mut e.desk, "", None);
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Press { x: 123, y: 182 }),
    );
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Move { x: 350, y: 182 }),
    );
    assert_eq!(e.desk.page().selection(), "Маяк");
    send(&mut e, &v, CanvasInput::Text('Ё'));
    v.paint(&mut e.desk, "", None);
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Move { x: 123, y: 182 }),
    );
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Release { x: 123, y: 182 }),
    );
    assert_eq!(e.desk.page().selection(), "");
    send(&mut e, &v, CanvasInput::Text('ж'));
    assert_eq!(e.desk.page().text(), "Ёж");
}

#[test]
fn save_shortcut_and_late_button_release_make_one_verified_copy() {
    let tmp = std::env::temp_dir().join(format!(
        "orbita-office-shortcut-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&tmp).unwrap();
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    e.desk.edit().insert("=6*7");
    v.paint(&mut e.desk, "", None);
    let (x, y) = (933, 31);
    assert_eq!(v.hit(x, y), Some(Hit::Save));
    e.event(CanvasInput::Frame(FrameInput::Press { x, y }), &v, &tmp, 1);
    assert!(!e.idle());
    e.event(
        CanvasInput::Key {
            key: CanvasKey::Letter('s'),
            ctrl: true,
            shift: false,
        },
        &v,
        &tmp,
        2,
    );
    assert!(e.idle());
    assert!(!e.desk.changed(1));
    let saved = tmp.join("Workbook-001.xlsx");
    assert_eq!(
        crate::storage::load(&saved).unwrap(),
        e.desk.page().state.file
    );
    e.event(
        CanvasInput::Frame(FrameInput::Release { x, y }),
        &v,
        &tmp,
        3,
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 1);
    std::fs::remove_file(saved).unwrap();
    std::fs::remove_dir(&tmp).unwrap();
}
