//! Trusted input ordering for native application surfaces.

use super::{SurfaceId, SurfaceStore, TextQueueError};

/// An already-resolved compositor action, not a message supplied by a guest.
///
/// The producer resolves shortcuts and inserts focus changes in their original
/// order. A batch of raw key presses plus a final mouse snapshot cannot supply
/// this guarantee.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrustedSurfaceInput {
    /// Apply a compositor focus decision. An unknown handle clears focus.
    Focus(Option<SurfaceId>),
    /// Enqueue one decoded scalar at this point in the input sequence.
    CommittedText(char),
}

impl SurfaceStore {
    /// Apply one `event: TrustedSurfaceInput` from the ordered compositor path.
    ///
    /// Focus events return `Ok(())`; text returns a `TextQueueError` for
    /// rejected scalars. Process events synchronously in source order.
    /// No raw shortcuts, delayed text or guest-defined focus targets belong here.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::{SurfaceStore, TrustedSurfaceInput};
    /// let mut store = SurfaceStore::default();
    /// let owner = NonZeroU64::new(1).unwrap();
    /// let window = store.create(owner, 1, 1).unwrap();
    /// store.route_input(TrustedSurfaceInput::Focus(Some(window))).unwrap();
    /// store.route_input(TrustedSurfaceInput::CommittedText('я')).unwrap();
    /// assert_eq!(store.pop_focused_text(owner, window), Some('я'));
    /// ```
    pub fn route_input(&mut self, event: TrustedSurfaceInput) -> Result<(), TextQueueError> {
        match event {
            TrustedSurfaceInput::Focus(id) => {
                self.focus(id);
                Ok(())
            }
            TrustedSurfaceInput::CommittedText(text) => self.queue_focused_text(text),
        }
    }

    /// Route a trusted batch whose text has no position among focus decisions.
    ///
    /// Apply `focus_decisions: &[Option<SurfaceId>]` in their known order.
    /// If the effective focus changed even once, drop the ambiguous
    /// `text: &str` rather than giving it to the window that ended the frame
    /// focused. The focus decisions still take effect. An empty batch only
    /// applies focus. Use `route_input` for genuinely ordered input.
    ///
    /// Otherwise return the number of committed Unicode scalars, or an
    /// error. With stable focus an invalid or oversized batch consumes no
    /// queue slots. The check visits at most one more scalar than fits.
    /// The caller resolves shortcuts before passing text.
    pub fn route_frame_text(
        &mut self, focus_decisions: &[Option<SurfaceId>], text: &str,
    ) -> Result<usize, TextQueueError> {
        let mut focus_changed = false;
        for &target in focus_decisions {
            let before = self.focused;
            self.focus(target);
            focus_changed |= self.focused != before;
        }
        if text.is_empty() { return Ok(0); }
        if focus_changed { return Err(TextQueueError::FocusChanged); }
        if self.focused.is_none() { return Err(TextQueueError::NoFocus); }
        let available = self.text.remaining();
        let mut count = 0;
        for scalar in text.chars() {
            if count == available { return Err(TextQueueError::Full); }
            if scalar.is_control() { return Err(TextQueueError::Control); }
            count += 1;
        }
        for scalar in text.chars() { self.text.push(scalar)?; }
        Ok(count)
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use core::num::NonZeroU64;

    #[test]
    fn routes_before_and_after_focus_change_without_transferring_pending_text() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let b = NonZeroU64::new(2).unwrap();
        let first = store.create(a, 1, 1).unwrap();
        let second = store.create(b, 1, 1).unwrap();
        let focus = TrustedSurfaceInput::Focus;
        let text = TrustedSurfaceInput::CommittedText;

        assert_eq!(store.route_input(text('x')), Err(TextQueueError::NoFocus));
        store.route_input(focus(Some(first))).unwrap();
        store.route_input(text('п')).unwrap();
        assert_eq!(store.pop_focused_text(a, first), Some('п'));
        store.route_input(text('я')).unwrap();
        store.route_input(focus(Some(second))).unwrap();
        assert_eq!(store.pop_focused_text(b, second), None);
        assert_eq!(store.route_input(text('\u{1b}')), Err(TextQueueError::Control));
        store.route_input(text('ю')).unwrap();
        assert_eq!(store.pop_focused_text(a, first), None);
        assert_eq!(store.pop_focused_text(b, second), Some('ю'));
        store.route_input(focus(Some(first))).unwrap();
        assert_eq!(store.pop_focused_text(a, first), None);
        store.end_session(a);
        assert_eq!(store.route_input(text('z')), Err(TextQueueError::NoFocus));
        store.route_input(focus(Some(first))).unwrap();
        assert_eq!(store.route_input(text('w')), Err(TextQueueError::NoFocus));
    }

    #[test]
    fn drops_ambiguous_text_after_switch_even_when_original_focus_returns() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let b = NonZeroU64::new(2).unwrap();
        let first = store.create(a, 1, 1).unwrap();
        let second = store.create(b, 1, 1).unwrap();
        assert_eq!(store.route_frame_text(&[Some(first)], ""), Ok(0));
        assert_eq!(store.route_frame_text(&[Some(first)], "до"), Ok(2));
        assert_eq!(store.route_frame_text(&[Some(second), Some(first)], "нет"), Err(TextQueueError::FocusChanged));
        assert_eq!(store.focused(), Some((a, first)));
        assert_eq!(store.pop_focused_text(a, first), None);
        assert_eq!(store.route_frame_text(&[Some(second)], "нет"), Err(TextQueueError::FocusChanged));
        assert_eq!(store.focused(), Some((b, second)));
        assert_eq!(store.pop_focused_text(b, second), None);
        assert_eq!(store.route_frame_text(&[], "да"), Ok(2));
        assert_eq!(store.pop_focused_text(b, second), Some('д'));
        assert_eq!(store.pop_focused_text(b, second), Some('а'));
    }

    #[test]
    fn restarted_process_cannot_reuse_the_previous_generation_or_its_text() {
        let mut store = SurfaceStore::default();
        let old = NonZeroU64::new(11).unwrap();
        let peer = NonZeroU64::new(12).unwrap();
        let restarted = NonZeroU64::new(13).unwrap();
        let old_window = store.create(old, 1, 1).unwrap();
        let peer_window = store.create(peer, 1, 1).unwrap();

        store.route_input(TrustedSurfaceInput::Focus(Some(old_window))).unwrap();
        assert_eq!(store.route_frame_text(&[], "до"), Ok(2));
        assert_eq!(store.end_session(old), 1);
        assert_eq!(store.focused(), None);

        let new_window = store.create(restarted, 1, 1).unwrap();
        assert_ne!(new_window, old_window);
        store.route_input(TrustedSurfaceInput::Focus(Some(new_window))).unwrap();
        assert_eq!(store.pop_focused_text(restarted, new_window), None);
        assert_eq!(store.route_frame_text(&[], "я😀"), Ok(2));
        assert_eq!(store.end_session(old), 0);
        assert_eq!(store.pop_focused_text(old, new_window), None);
        assert_eq!(store.pop_focused_text(restarted, old_window), None);
        assert_eq!(store.pop_focused_text(peer, new_window), None);
        assert_eq!(store.pop_focused_text(restarted, new_window), Some('я'));
        assert_eq!(store.pop_focused_text(restarted, new_window), Some('😀'));
        assert_eq!(store.pop_focused_text(restarted, new_window), None);

        store.route_input(TrustedSurfaceInput::Focus(Some(peer_window))).unwrap();
        assert_eq!(store.route_frame_text(&[], "д"), Ok(1));
        assert_eq!(store.end_session(restarted), 1);
        assert_eq!(store.pop_focused_text(peer, peer_window), Some('д'));
    }

    #[test]
    fn drains_whole_utf8_scalars_only_for_the_focused_generation() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(21).unwrap();
        let peer = NonZeroU64::new(22).unwrap();
        let id = store.create(owner, 1, 1).unwrap();
        let peer_id = store.create(peer, 1, 1).unwrap();
        store.focus(Some(id));
        // Advance and wrap the backing queue; mixed-width text remains FIFO.
        for _ in 0..super::super::MAX_FOCUSED_TEXT_EVENTS - 2 {
            store.queue_focused_text('X').unwrap();
            assert_eq!(store.pop_focused_text(owner, id), Some('X'));
        }
        assert_eq!(store.route_frame_text(&[], "aя🦀z"), Ok(4));
        let mut out = [0xff; 5];
        assert_eq!(store.drain_focused_text_utf8(peer, id, &mut out), 0);
        assert_eq!(store.drain_focused_text_utf8(owner, peer_id, &mut out), 0);
        assert_eq!(out, [0xff; 5]);
        assert_eq!(store.drain_focused_text_utf8(owner, id, &mut []), 0);
        assert_eq!(store.drain_focused_text_utf8(owner, id, &mut out), 3);
        assert_eq!(&out[..3], "aя".as_bytes());
        assert_eq!(out[3..], [0xff; 2]);
        assert_eq!(store.drain_focused_text_utf8(owner, id, &mut out[..3]), 0);
        assert_eq!(store.drain_focused_text_utf8(owner, id, &mut out), 5);
        assert_eq!(&out, "🦀z".as_bytes());
        store.queue_focused_text('w').unwrap();
        store.focus(Some(peer_id));
        assert_eq!(store.drain_focused_text_utf8(peer, peer_id, &mut out), 0);
        assert_eq!(store.drain_focused_text_utf8(owner, id, &mut out), 0);
    }

    #[test]
    fn delivery_error_leaves_wrapped_queue_intact_and_retry_consumes_only_the_prefix() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(31).unwrap();
        let id = store.create(owner, 1, 1).unwrap();
        store.focus(Some(id));
        for _ in 0..super::super::MAX_FOCUSED_TEXT_EVENTS - 1 {
            store.queue_focused_text('x').unwrap();
            assert_eq!(store.pop_focused_text(owner, id), Some('x'));
        }
        assert_eq!(store.route_frame_text(&[], "aя🦀z"), Ok(4));
        let mut scratch = [0xcc; 5];
        let fail = store.try_deliver_focused_text_utf8(owner, id, &mut scratch, |prefix| {
            assert_eq!(prefix, "aя".as_bytes());
            Err("destination rejected")
        });
        assert_eq!(fail, Err("destination rejected"));
        assert_eq!(&scratch[3..], &[0xcc; 2]);
        assert_eq!(store.try_deliver_focused_text_utf8(owner, id, &mut scratch, |prefix| {
            assert_eq!(prefix, "aя".as_bytes());
            Ok::<(), ()>(())
        }), Ok(3));
        assert_eq!(store.pop_focused_text(owner, id), Some('🦀'));
        assert_eq!(store.pop_focused_text(owner, id), Some('z'));
        assert_eq!(store.pop_focused_text(owner, id), None);
    }

    #[test]
    fn stale_owner_small_buffer_and_empty_queue_never_invoke_delivery() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(41).unwrap();
        let peer = NonZeroU64::new(42).unwrap();
        let id = store.create(owner, 1, 1).unwrap();
        let other = store.create(peer, 1, 1).unwrap();
        store.focus(Some(id));
        let mut scratch = [0xcc; 4];
        fn never(_: &[u8]) -> Result<(), ()> { panic!("delivery must not run") }
        assert_eq!(store.try_deliver_focused_text_utf8(owner, id, &mut scratch, never), Ok(0));
        assert_eq!(store.route_frame_text(&[], "🦀"), Ok(1));
        assert_eq!(store.try_deliver_focused_text_utf8(peer, id, &mut scratch, never), Ok(0));
        assert_eq!(store.try_deliver_focused_text_utf8(owner, other, &mut scratch, never), Ok(0));
        assert_eq!(store.try_deliver_focused_text_utf8(owner, id, &mut scratch[..3], never), Ok(0));
        assert_eq!(scratch, [0xcc; 4]);
        store.focus(Some(other));
        assert_eq!(store.try_deliver_focused_text_utf8(owner, id, &mut scratch, never), Ok(0));
        assert_eq!(store.try_deliver_focused_text_utf8(peer, other, &mut scratch, never), Ok(0));
    }

    #[test]
    fn rejects_entire_stable_focus_batch_on_controls_or_overflow() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(1).unwrap();
        let window = store.create(owner, 1, 1).unwrap();
        assert_eq!(store.route_frame_text(&[], "x"), Err(TextQueueError::NoFocus));
        store.focus(Some(window));
        let n = super::super::MAX_FOCUSED_TEXT_EVENTS;
        assert_eq!(store.route_frame_text(&[], &"я".repeat(n - 1)), Ok(n - 1));
        assert_eq!(store.route_frame_text(&[], "аб"), Err(TextQueueError::Full));
        for _ in 0..n - 1 { assert_eq!(store.pop_focused_text(owner, window), Some('я')); }
        assert_eq!(store.pop_focused_text(owner, window), None);
        assert_eq!(store.route_frame_text(&[], "а\u{1b}б"), Err(TextQueueError::Control));
        assert_eq!(store.pop_focused_text(owner, window), None);
    }

}
