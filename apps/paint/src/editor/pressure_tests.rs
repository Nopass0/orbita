use super::*;
use crate::{burst, document::HEIGHT};
use std::collections::VecDeque;

fn thickness(doc: &Document, x: usize) -> usize {
    (0..HEIGHT).filter(|&y| doc.pixel(x, y) != 0).count()
}

// Exercise the exact encoded event path, including a pressure-only update,
// a sparse sample interval, the burst reader and the final history commit.
fn stroke(view: &View, mode: Pressure, force: Option<(u16, u16)>) -> Editor {
    let mut editor = Editor::new(Document::default());
    editor.pressure = mode;
    editor.width = 36;
    let board = view.paper();
    let y = board.y + 116;
    let mut queue = VecDeque::new();
    let mut push = |frame, pressure| {
        let event = CanvasSample {
            input: CanvasInput::Frame(frame),
            pressure,
        };
        queue.push_back(event.encode().unwrap());
    };
    push(FrameInput::Press { x: board.x + 40, y }, force.map(|f| f.0));
    push(
        FrameInput::Move {
            x: board.x + 100,
            y,
        },
        force.map(|f| f.0),
    );
    push(
        FrameInput::Move {
            x: board.x + 340,
            y,
        },
        force.map(|f| f.1),
    );
    push(
        FrameInput::Move {
            x: board.x + 400,
            y,
        },
        force.map(|f| f.1),
    );
    push(
        FrameInput::Release {
            x: board.x + 400,
            y,
        },
        None,
    );
    assert_eq!(
        burst::read(
            |_| CanvasSample::decode(queue.pop_front().unwrap()).unwrap(),
            |sample| editor.event(sample, view, Path::new(".")),
        ),
        Some(Redraw::Full)
    );
    assert!(queue.is_empty() && editor.idle());
    editor
}

#[test]
fn the_saved_brush_pixels_taper_and_fixed_or_mouse_strokes_are_unchanged() {
    let view = View::new(Default::default()).unwrap();
    let mut pen = stroke(&view, Pressure::Normal, Some((0, 65535)));
    let doc = &pen.history.doc;
    assert_eq!(thickness(doc, 70), 3);
    assert_eq!(thickness(doc, 370), 37);
    let middle = thickness(doc, 220);
    assert!((19..=23).contains(&middle));
    assert!((40..=400).all(|x| doc.pixel(x, 116) != 0));
    let mouse = stroke(&view, Pressure::Normal, None);
    let fixed = stroke(&view, Pressure::Off, Some((0, 65535)));
    let full = stroke(&view, Pressure::Normal, Some((65535, 65535)));
    assert_eq!(mouse.history.doc, fixed.history.doc);
    assert_eq!(mouse.history.doc, full.history.doc);
    for x in 40..=400 {
        assert_eq!(thickness(&mouse.history.doc, x), 37);
    }
    assert!(pen.history.back(false));
    assert_eq!(pen.history.doc, Document::default());
    assert!(!pen.history.can_undo());
    assert!(pen.history.back(true));
    assert_eq!(thickness(&pen.history.doc, 70), 3);
}

#[test]
fn changing_pressure_without_motion_updates_the_dot_and_lift_never_paints_hover() {
    let view = View::new(Default::default()).unwrap();
    let mut editor = Editor::new(Document::default());
    let home = Path::new(".");
    let (x, y) = (view.paper().x + 80, view.paper().y + 91);
    for (frame, force, size) in [
        (FrameInput::Press { x, y }, Some(0), 3),
        (FrameInput::Move { x, y }, Some(65535), 11),
        (
            FrameInput::Release {
                x: x + 200,
                y: y + 200,
            },
            None,
            11,
        ),
    ] {
        editor.event(
            CanvasSample {
                input: CanvasInput::Frame(frame),
                pressure: force,
            },
            &view,
            home,
        );
        assert_eq!(thickness(&editor.history.doc, 80), size);
    }
    assert_eq!(thickness(&editor.history.doc, 180), 0);
    // The next mouse gesture has its own fixed radius and final endpoint.
    for frame in [
        FrameInput::Press { x: x + 100, y },
        FrameInput::Release { x: x + 170, y },
    ] {
        editor.event(CanvasInput::Frame(frame), &view, home);
    }
    assert_eq!(thickness(&editor.history.doc, 235), 11);
    assert_eq!(editor.width, 10);
}

#[test]
fn pen_sensitivity_is_selectable_and_cannot_modify_shapes_or_mouse_widths() {
    let view = View::new(Default::default()).unwrap();
    let mut editor = Editor::new(Document::default());
    let home = Path::new(".");
    let pressure = view.scene.get("pressure").unwrap().style.rect;
    let (x, y) = (pressure.x + 2, pressure.y + 2);
    for event in [FrameInput::Press { x, y }, FrameInput::Release { x, y }] {
        editor.event(CanvasInput::Frame(event), &view, home);
    }
    assert_eq!(editor.pressure, Pressure::Soft);
    for (mode, r) in [
        (Pressure::Soft, 14),
        (Pressure::Firm, 5),
        (Pressure::Off, 18),
        (Pressure::Normal, 10),
    ] {
        assert_eq!(editor.pressure, mode);
        assert_eq!(mode.radius(Tool::Brush, 36, Some(32768)), r);
        assert_eq!(mode.radius(Tool::Eraser, 36, Some(32768)), r);
        assert_eq!(mode.radius(Tool::Rect, 36, Some(2)), 18);
        assert_eq!(mode.radius(Tool::Brush, 36, None), 18);
        assert_eq!(
            editor.event(CanvasInput::Text('p'), &view, home),
            Redraw::Controls
        );
    }
    assert!(!editor.history.can_undo());
}
