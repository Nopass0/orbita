//! Drain a short pointer burst in order before submitting a single preview.
//! No application commands or saved drawing data are coalesced.
use crate::{CanvasInput, FrameInput, Redraw};
use orbita_sdk::view::CanvasSample;

const LIMIT: usize = 12;

/// None means that the owning surface closed. Poll again only while
/// processing motion or an active gesture. A release always commits the
/// current stroke before painting, a resize invalidates the old geometry.
pub(crate) fn read<T: Copy + Into<CanvasSample>>(
    mut wait: impl FnMut(u32) -> T,
    mut deliver: impl FnMut(T) -> Redraw,
) -> Option<Redraw> {
    let mut redraw = Redraw::None;
    for i in 0..LIMIT {
        let sample = wait(if i == 0 { 300 } else { 1 });
        let CanvasSample { input, .. } = sample.into();
        match input {
            CanvasInput::Frame(FrameInput::Closed) => return None,
            CanvasInput::Frame(FrameInput::Idle) => break,
            _ => {}
        }
        let change = deliver(sample);
        if change == Redraw::Full || redraw == Redraw::None {
            redraw = change;
        }
        if !matches!(
            input,
            CanvasInput::Frame(FrameInput::Press { .. } | FrameInput::Move { .. })
        ) {
            break;
        }
    }
    Some(redraw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Editor, View};
    use std::{collections::VecDeque, path::Path};

    #[test]
    fn one_preview_keeps_every_vertex_and_ends_on_release() {
        let view = View::new(Default::default()).unwrap();
        let board = view.paper();
        let mut editor = Editor::new(Default::default());
        let dot = |x, y| CanvasInput::Frame(FrameInput::Move { x, y });
        let mut q = VecDeque::from([
            CanvasInput::Frame(FrameInput::Press { x: board.x + 5, y: board.y + 5 }),
            dot(board.x + 80, board.y + 80),
            dot(board.x + 160, board.y + 5),
            CanvasInput::Frame(FrameInput::Release { x: board.x + 182, y: board.y + 50 }),
            CanvasInput::Text('g'),
        ]);
        let mut timeouts = vec![];
        let redraw = read(
            |ms| { timeouts.push(ms); q.pop_front().unwrap() },
            |input| editor.event(input, &view, Path::new(".")),
        );
        assert_eq!(redraw, Some(Redraw::Full));
        assert_eq!(timeouts, [300, 1, 1, 1]);
        assert_eq!(q.pop_front(), Some(CanvasInput::Text('g')));
        assert!(editor.idle() && editor.history.can_undo());
        for (x, y) in [(5, 5), (80, 80), (160, 5), (182, 50)] {
            assert_ne!(editor.history.doc.pixel(x, y), 0);
        }
        assert_eq!(editor.history.doc.pixel(80, 5), 0);
    }

    #[test]
    fn release_on_next_turn_finishes_one_undoable_stroke() {
        let view = View::new(Default::default()).unwrap();
        let board = view.paper();
        let mut editor = Editor::new(Default::default());
        let before = editor.history.doc.clone();
        let y = board.y + 35;
        let mut q = VecDeque::from([CanvasInput::Frame(FrameInput::Press { x: board.x + 5, y })]);
        for i in 1..LIMIT {
            q.push_back(CanvasInput::Frame(FrameInput::Move { x: board.x + i as u16 * 9, y }));
        }
        let release = CanvasInput::Frame(FrameInput::Release { x: board.x + 144, y });
        q.push_back(release);
        for finished in [false, true] {
            assert_eq!(read(|_| q.pop_front().unwrap(), |input| {
                editor.event(input, &view, Path::new("."))
            }), Some(Redraw::Full));
            assert_eq!(editor.idle(), finished);
            assert_eq!(editor.history.can_undo(), finished);
            if !finished {
                assert_eq!(q.front(), Some(&release));
            }
        }
        assert!(q.is_empty());
        for x in 5..=144 {
            assert_ne!(editor.history.doc.pixel(x, 35), 0);
        }
        assert!(editor.history.back(false));
        assert_eq!(editor.history.doc, before);
        assert!(!editor.history.can_undo());
    }

    #[test]
    fn bounded_bursts_never_consume_the_next_action() {
        let move_event = CanvasInput::Frame(FrameInput::Move { x: 1, y: 1 });
        let mut q = [move_event; LIMIT].into_iter();
        let mut count = 0;
        assert_eq!(read(|_| q.next().unwrap(), |_| {
            count += 1;
            match count {
                1 => Redraw::Controls,
                2 => Redraw::Full,
                _ => Redraw::None,
            }
        }), Some(Redraw::Full));
        assert_eq!(count, LIMIT);
        for (event, delivered, expected) in [
            (FrameInput::Closed, 1, None),
            (FrameInput::Idle, 1, Some(Redraw::Controls)),
            (FrameInput::Resize { width: 900, height: 600, maximized: true }, 2, Some(Redraw::Controls)),
        ] {
            let mut q = [move_event, CanvasInput::Frame(event)].into_iter();
            let mut got = vec![];
            assert_eq!(read(|_| q.next().unwrap(), |input| {
                got.push(input);
                Redraw::Controls
            }), expected);
            assert_eq!(got.len(), delivered);
        }
    }
}
