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

#[test]
fn drag_and_toolbar_sort_keep_the_selected_rows_in_both_palettes() {
    use orbita_sdk::sys::appearance::{Language, Theme};
    for (theme, language) in [
        (Theme::Dark, Language::Russian),
        (Theme::Light, Language::English),
    ] {
        let mut v = View::new(Appearance { theme, language }).unwrap();
        let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
        e.desk
            .edit()
            .paste("Trip\tQty\r\nMorning\t12\r\nNoon\t7\r\nEvening\t7");
        v.paint(&mut e.desk, "", None);
        let frame = |e: &mut Editor, v: &View, input| send(e, v, CanvasInput::Frame(input));
        frame(&mut e, &v, FrameInput::Press { x: 285, y: 331 });
        frame(&mut e, &v, FrameInput::Move { x: 156, y: 296 });
        assert_eq!(e.desk.page().cells().unwrap().to_string(), "A3:B4");
        v.paint(&mut e.desk, "", None);
        frame(&mut e, &v, FrameInput::Release { x: 156, y: 263 });
        assert_eq!(e.desk.page().cells().unwrap().to_string(), "A2:B4");
        for x in [326, 78] {
            v.paint(&mut e.desk, "", None);
            frame(&mut e, &v, FrameInput::Press { x, y: 92 });
            frame(&mut e, &v, FrameInput::Release { x, y: 92 });
        }
        assert_eq!(e.desk.page().sort_column(), Some(2));
        assert_eq!(
            e.desk.page().copy_selection().unwrap(),
            "Noon\t7\r\nEvening\t7\r\nMorning\t12"
        );
        send(
            &mut e,
            &v,
            CanvasInput::Key {
                key: CanvasKey::Letter('z'),
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(
            e.desk.page().copy_selection().unwrap(),
            "Morning\t12\r\nNoon\t7\r\nEvening\t7"
        );
    }
}

#[test]
fn range_drag_respects_a_bad_draft_and_a_stale_release() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    e.desk.edit().insert("=A+");
    v.paint(&mut e.desk, "", None);
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Press { x: 156, y: 263 }),
    );
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Move { x: 285, y: 331 }),
    );
    assert_eq!(e.desk.page().draft.as_deref(), Some("=A+"));
    assert!(e.desk.page().warning.is_some());
    assert!(e.desk.page().cells().is_none());
    send(
        &mut e,
        &v,
        CanvasInput::Key {
            key: CanvasKey::Escape,
            ctrl: false,
            shift: false,
        },
    );
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Release { x: 285, y: 331 }),
    );
    assert_eq!(e.desk.page().state.cell, Address::parse("A1").unwrap());
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Press { x: 156, y: 263 }),
    );
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Move { x: 285, y: 331 }),
    );
    send(&mut e, &v, CanvasInput::Text('9'));
    send(
        &mut e,
        &v,
        CanvasInput::Frame(FrameInput::Release { x: 410, y: 262 }),
    );
    assert_eq!(e.desk.page().state.cell, Address::parse("B4").unwrap());
    assert!(e.desk.page().cells().is_none());
    assert_eq!(e.desk.page().text(), "9");
}

#[test]
fn the_largest_rectangle_only_paints_visible_positions_and_rejects_an_oversized_cut() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    e.desk.edit().paste("10\t20\n30\t40");
    let before = e.desk.page().state.file.clone();
    let (start, end) = (
        Address::parse("A1").unwrap(),
        Address::parse("XFD1048576").unwrap(),
    );
    for (a, b) in [(start, end), (end, start)] {
        e.desk.edit().drag_cells(a, b);
        v.paint(&mut e.desk, "", None);
        assert_eq!(e.desk.page().cells().unwrap().area(), 1u64 << 34);
        send(
            &mut e,
            &v,
            CanvasInput::Key {
                key: CanvasKey::Letter('x'),
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(e.desk.page().state.file, before);
        assert!(e.notice.contains("4096"));
    }
}

#[test]
fn a_range_formula_is_visible_in_its_empty_target_before_enter() {
    let mut v = View::new(Appearance::default()).unwrap();
    let mut e = Editor::new(crate::open(["book".into()].into_iter()).unwrap());
    e.desk.edit().paste("10\n12");
    e.desk.edit().pick_cell(Address::parse("A3").unwrap());
    v.paint(&mut e.desk, "", None);
    let interior = |v: &View| {
        let width = v.frame.bounds().w as usize;
        (287..307)
            .flat_map(|y| {
                let start = (width * y + 104) * 3;
                &v.frame.bytes()[start..start + 110 * 3]
            })
            .copied()
            .collect::<Vec<_>>()
    };
    let blank = interior(&v);
    e.desk
        .edit()
        .drag_cells(Address::parse("A1").unwrap(), Address::parse("A2").unwrap());
    e.desk.edit().tool(3);
    assert_eq!(e.desk.page().draft.as_deref(), Some("=SUM(A1:A2)"));
    assert_eq!(e.desk.page().state.cell, Address::parse("A3").unwrap());
    v.paint(&mut e.desk, "", None);
    assert!(blank != interior(&v));
    e.desk.edit().key(CanvasKey::Escape, false, false);
    v.paint(&mut e.desk, "", None);
    assert!(blank == interior(&v));
}
