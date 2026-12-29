//! Adjacent layout characters stay in the mailbox of the interactive canvas
//! which received them. No key, pointer action or clipboard grant can join a run.
use super::{Mailbox, WindowEvent};
use alloc::collections::VecDeque;
use orbita_abi::window::CanvasInput;

impl Mailbox {
    /// Count the current head and pending text, excluding timeouts and the
    /// terminal close sentinel. Observing never drains an event or a grant.
    #[cfg(feature = "source-key-proof")]
    pub fn pending_actions(&self) -> usize {
        usize::from(self.event.is_some() && !self.closed()) + self.typed.len()
    }

    pub(crate) fn poll_canvas(&mut self, input: Option<f64>, events: &mut VecDeque<WindowEvent>) {
        if self.event.is_some() || !self.typed.is_empty() {
            return;
        }
        self.poll_client(input, || events.pop_front());
        if !matches!(
            self.event.and_then(CanvasInput::decode),
            Some(CanvasInput::Text(_))
        ) {
            return;
        }
        // Keep the normal head and at most 30 additional characters. A
        // shortcut or motion is always processed through its normal path.
        while self.typed.len() < 30 {
            let Some(CanvasInput::Text(c)) =
                events.front().and_then(|e| CanvasInput::decode(e.word))
            else {
                break;
            };
            self.typed.push_back(c);
            events.pop_front();
        }
    }

    pub(super) fn take_text(&mut self) -> Option<u64> {
        CanvasInput::Text(self.typed.pop_front()?).encode()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_updates::PasteError;
    use orbita_abi::window::{CanvasKey, FrameInput};

    fn event(c: char) -> WindowEvent {
        WindowEvent::keyboard(CanvasInput::Text(c), "").unwrap()
    }

    fn word(c: char) -> Option<u64> {
        CanvasInput::Text(c).encode()
    }

    #[cfg(feature = "source-key-proof")]
    #[test]
    fn pending_count_matches_the_actual_run_limit_and_excludes_timeouts_and_close() {
        let mut b = Mailbox::default();
        b.wait(0, 1);
        assert!(b.ready(1));
        assert_eq!(b.pending_actions(), 0);
        let mut q = (0..32).map(|_| event('z')).collect();
        b.poll_canvas(None, &mut q);
        assert_eq!(q.len(), 1);
        for expected in (1..=31).rev() {
            assert_eq!(b.pending_actions(), expected);
            assert_eq!(b.pending_actions(), expected);
            assert_eq!(b.take(1), word('z'));
        }
        assert_eq!(b.pending_actions(), 0);
        b.poll_canvas(None, &mut q);
        assert_eq!(b.pending_actions(), 1);
        b.poll(false, || panic!("closed"));
        assert_eq!(b.pending_actions(), 0);
        assert!(b.closed());
    }

    #[test]
    fn one_turn_can_drain_a_run_but_never_the_next_shortcut() {
        let mut b = Mailbox::default();
        let paste = WindowEvent::keyboard(
            CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                shift: false,
            },
            "copied",
        )
        .unwrap();
        let mut q = VecDeque::from([event('a'), event('Я'), event('🌏'), paste, event('z')]);
        b.poll_canvas(Some(0.125), &mut q);
        assert_eq!(b.take(0), word('a'));
        assert!(b.ready(1));
        b.poll_canvas(None, &mut q);
        b.poll_client(None, || panic!("cannot replace pending text"));
        assert_eq!(q.len(), 2);
        assert_eq!(b.take(1), word('Я'));
        assert_eq!(b.take(1), word('🌏'));
        assert_eq!(b.response_time(), Some(0.125));
        assert_eq!(b.take(1), None);
        assert_eq!(b.take_paste(50), Err(PasteError::Unavailable));
        b.poll_canvas(None, &mut q);
        assert!(b.take(2).is_some());
        assert_eq!(q.len(), 1);
        assert_eq!(b.take_paste(50).unwrap(), "copied");
        b.poll_canvas(None, &mut q);
        assert_eq!(b.take(2), word('z'));
        assert_eq!(b.take_paste(50), Err(PasteError::Unavailable));
    }

    #[test]
    fn close_discards_text_even_between_two_waits() {
        for delivered in 0..=2 {
            let mut b = Mailbox::default();
            let mut q = VecDeque::from([event('x'), event('y'), event('z')]);
            b.poll_canvas(Some(0.25), &mut q);
            for c in "xy".chars().take(delivered) {
                assert_eq!(b.take(1), word(c));
            }
            assert!(q.is_empty());
            b.poll(false, || panic!("closed mailbox must not poll"));
            assert!(b.typed.is_empty());
            assert_eq!(b.response_time(), None);
            q.push_back(event('!'));
            b.poll_canvas(None, &mut q);
            assert_eq!(q.len(), 1);
            for _ in 0..2 {
                assert_eq!(b.take(2), Some(u64::MAX));
            }
        }
    }

    #[test]
    fn queued_characters_stop_at_pointer_release_and_keep_deadline_priority() {
        let release = CanvasInput::Frame(FrameInput::Release { x: 9, y: 7 }).encode().unwrap();
        let mut q = VecDeque::from([event('a'), event('b'), release.into(), event('c')]);
        let mut b = Mailbox::default();
        b.wait(0, 10);
        b.poll_canvas(Some(0.2), &mut q);
        assert_eq!(b.take(10), word('a'));
        assert_eq!(b.take(10), word('b'));
        assert_eq!(b.take(10), None);
        b.poll_canvas(None, &mut q);
        assert_eq!(b.take(11), Some(release));
        assert_eq!(q.len(), 1);
        b.poll_canvas(None, &mut q);
        assert_eq!(b.take(12), word('c'));
    }

    #[test]
    fn batches_stay_bounded_even_with_a_long_external_queue() {
        let mut q = "y".repeat(64).chars().map(event).collect();
        let mut b = Mailbox::default();
        b.poll_canvas(None, &mut q);
        assert_eq!(q.len(), 64 - 31);
        for _ in 0..31 {
            assert_eq!(b.take(1), word('y'));
        }
        assert!(!b.ready(1));
    }
}
