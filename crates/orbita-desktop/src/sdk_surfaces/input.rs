//! Trusted input ordering for native application surfaces.

use super::{SurfaceId, SurfaceOwner, SurfaceStore, TextQueueError};

/// The compositor's snapshot of one continuous focus period.
///
/// Only return this token to the same store that issued it. It is host state,
/// not a serialized event or an application request. Switching away and back
/// to the same window starts a new period.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusedTextTarget {
    owner: SurfaceOwner,
    surface: SurfaceId,
    revision: u64,
}

/// Failure of a trusted read prepared during a specific focus period.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparedTextDeliveryError<E> {
    /// Focus no longer matches the captured period; nothing was staged.
    FocusChanged,
    /// The receiver rejected the entire prefix; queued text was preserved.
    Receiver(E),
}

/// An already-resolved compositor action, not a message supplied by a guest.
///
/// The producer resolves shortcuts and inserts focus changes in their original
/// order. A batch of raw key presses plus a final mouse snapshot cannot supply
/// this guarantee.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrustedSurfaceInput<'a> {
    /// Apply a compositor focus decision. An unknown handle clears focus.
    Focus(Option<SurfaceId>),
    /// Enqueue one decoded scalar at this point in the input sequence.
    CommittedText(char),
    /// Enqueue a complete decoded commit at its exact position in the input sequence.
    CommittedBatch(&'a str),
}

impl SurfaceStore {
    /// Capture the focus when the compositor starts preparing deferred text.
    ///
    /// Returns no target without a focused surface or when revisions are
    /// exhausted. Capture before deferring work; never recapture on completion
    /// to make an old result appear current. For already ordered input, use
    /// [`Self::route_input`] instead.
    pub fn focused_text_target(&self) -> Option<FocusedTextTarget> {
        if self.focus_revision == u64::MAX {
            return None;
        }
        let (owner, surface) = self.focused()?;
        Some(FocusedTextTarget { owner, surface, revision: self.focus_revision })
    }

    /// Commit decoded `text` prepared for a previously captured `target`.
    ///
    /// A stale target returns [`TextQueueError::FocusChanged`] without
    /// inspecting or consuming any previously queued text. A current target
    /// admits all of the batch or none, returning the Unicode scalar count.
    /// The compositor must serialize completion ordering and submit each
    /// result once. This does not provide a guest input syscall.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::{SurfaceStore, TextQueueError};
    /// let mut store = SurfaceStore::default();
    /// let id = store.create(NonZeroU64::new(1).unwrap(), 1, 1).unwrap();
    /// store.focus(Some(id));
    /// let previous = store.focused_text_target().unwrap();
    /// store.focus(None);
    /// store.focus(Some(id));
    /// assert_eq!(store.route_prepared_text(previous, "старое"), Err(TextQueueError::FocusChanged));
    /// let current = store.focused_text_target().unwrap();
    /// assert_eq!(store.route_prepared_text(current, "я"), Ok(1));
    /// ```
    pub fn route_prepared_text(
        &mut self, target: FocusedTextTarget, text: &str,
    ) -> Result<usize, TextQueueError> {
        if self.focused_text_target() != Some(target) {
            return Err(TextQueueError::FocusChanged);
        }
        self.enqueue_text_batch(text)
    }

    /// Deliver the next FIFO text for a previously captured focus period.
    ///
    /// Capture `target` in this store *before* deferring the read. Changed
    /// focus rejects it without calling `deliver` or writing to the
    /// kernel-owned `scratch`. On current focus, this reads the next complete
    /// UTF-8 prefix that fits at delivery time; it is not a snapshot of the
    /// queue at capture time. An empty queue or short buffer returns zero.
    ///
    /// The trusted caller orders read completions and submits each once.
    /// The receiver accepts the entire prefix or returns an error; on error
    /// the queue is intact, although `scratch` may contain staged bytes.
    /// No guest pointers, syscall, or keyboard routing are provided.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::{PreparedTextDeliveryError, SurfaceStore};
    /// let mut store = SurfaceStore::default();
    /// let id = store.create(NonZeroU64::new(1).unwrap(), 1, 1).unwrap();
    /// store.focus(Some(id));
    /// let old = store.focused_text_target().unwrap();
    /// store.focus(None);
    /// store.focus(Some(id));
    /// let current = store.focused_text_target().unwrap();
    /// store.route_prepared_text(current, "я").unwrap();
    /// let mut scratch = [0; 2];
    /// assert_eq!(
    ///     store.try_deliver_prepared_text_utf8(old, &mut scratch, |_| Ok::<(), ()>(())),
    ///     Err(PreparedTextDeliveryError::FocusChanged)
    /// );
    /// assert_eq!(store.try_deliver_prepared_text_utf8(current, &mut scratch, |_| Ok::<(), ()>(())), Ok(2));
    /// assert_eq!(&scratch, "я".as_bytes());
    /// ```
    pub fn try_deliver_prepared_text_utf8<E>(
        &mut self, target: FocusedTextTarget, scratch: &mut [u8],
        deliver: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<usize, PreparedTextDeliveryError<E>> {
        if self.focused_text_target() != Some(target) {
            return Err(PreparedTextDeliveryError::FocusChanged);
        }
        self.text
            .try_deliver_utf8(scratch, deliver)
            .map_err(PreparedTextDeliveryError::Receiver)
    }

    /// Apply one `event: TrustedSurfaceInput` from the ordered compositor path.
    ///
    /// Focus events return `Ok(())`; text returns a `TextQueueError` for
    /// rejected scalars. Process events synchronously in source order.
    /// A batch is admitted atomically under the focus at this event; an empty
    /// commit is a no-op. No raw shortcuts, delayed text or guest-defined
    /// focus targets belong here.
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
    pub fn route_input(&mut self, event: TrustedSurfaceInput<'_>) -> Result<(), TextQueueError> {
        match event {
            TrustedSurfaceInput::Focus(id) => {
                self.focus(id);
                Ok(())
            }
            TrustedSurfaceInput::CommittedText(text) => self.queue_focused_text(text),
            TrustedSurfaceInput::CommittedBatch(text) => self.enqueue_positioned_text(text).map(|_| ()),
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
        if !text.is_empty() && focus_changed { return Err(TextQueueError::FocusChanged); }
        self.enqueue_positioned_text(text)
    }

    /// Enqueue known-position `text: &str` to the current focus.
    ///
    /// Returns its scalar count, zero for empty text, or an error without
    /// changing the queue. This helper does not resolve ambiguous ordering.
    fn enqueue_positioned_text(&mut self, text: &str) -> Result<usize, TextQueueError> {
        if text.is_empty() { return Ok(0); }
        if self.focused.is_none() { return Err(TextQueueError::NoFocus); }
        self.enqueue_text_batch(text)
    }

    /// Append an already-authorized batch; reject it as a unit on invalid input.
    ///
    /// Returns the scalar count. Capacity is checked before any push, so an
    /// invalid or overlong `text` cannot overwrite or consume earlier input.
    fn enqueue_text_batch(&mut self, text: &str) -> Result<usize, TextQueueError> {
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

    /// A normal application switch invalidates a prepared read, even on return.
    #[test]
    fn prepared_read_only_delivers_in_its_original_focus_period() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(1).unwrap();
        let first = store.create(owner, 1, 1).unwrap();
        let peer = store.create(owner, 1, 1).unwrap();
        store.focus(Some(first));
        let prior = store.focused_text_target().unwrap();
        store.focus(Some(peer));
        store.focus(Some(first));
        let now = store.focused_text_target().unwrap();
        store.route_prepared_text(now, "я🦀").unwrap();
        let mut scratch = [0xff; 4];
        assert_eq!(
            store.try_deliver_prepared_text_utf8(prior, &mut scratch, |_| -> Result<(), ()> {
                panic!("stale receiver called")
            }),
            Err(PreparedTextDeliveryError::FocusChanged)
        );
        assert_eq!(scratch, [0xff; 4]);
        assert_eq!(
            store.try_deliver_prepared_text_utf8(now, &mut scratch, |bytes| {
                assert_eq!(bytes, "я".as_bytes());
                Ok::<(), ()>(())
            }),
            Ok(2)
        );
        assert_eq!(store.pop_focused_text(owner, first), Some('🦀'));
    }

    /// Rejecting a delivery or offering a short buffer does not pop the FIFO.
    #[test]
    fn prepared_read_retries_original_utf8_in_fifo_order() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(2).unwrap();
        let window = store.create(owner, 1, 1).unwrap();
        store.focus(Some(window));
        let target = store.focused_text_target().unwrap();
        store.route_prepared_text(target, "🦀я").unwrap();
        store.focus(Some(window));
        let mut scratch = [0; 8];
        assert_eq!(
            store.try_deliver_prepared_text_utf8(target, &mut scratch, |bytes| {
                assert_eq!(bytes, "🦀я".as_bytes());
                Err("try again")
            }),
            Err(PreparedTextDeliveryError::Receiver("try again"))
        );
        assert_eq!(
            store.try_deliver_prepared_text_utf8(target, &mut scratch[..3], |_| -> Result<(), ()> {
                panic!("split scalar")
            }),
            Ok(0)
        );
        assert_eq!(
            store.try_deliver_prepared_text_utf8(target, &mut scratch, |bytes| {
                assert_eq!(bytes, "🦀я".as_bytes());
                Ok::<(), ()>(())
            }),
            Ok(6)
        );
        assert_eq!(store.pop_focused_text(owner, window), None);
    }

    /// Refocusing the same handle is stable; leaving it and returning is not.
    #[test]
    fn deferred_text_never_crosses_a_focus_round_trip() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let b = NonZeroU64::new(2).unwrap();
        let first = store.create(a, 1, 1).unwrap();
        let second = store.create(b, 1, 1).unwrap();
        assert_eq!(store.focused_text_target(), None);
        store.focus(Some(first));
        let old = store.focused_text_target().unwrap();
        store.focus(Some(first));
        assert_eq!(store.route_prepared_text(old, "я"), Ok(1));
        assert_eq!(store.pop_focused_text(a, first), Some('я'));
        store.focus(Some(second));
        let other = store.focused_text_target().unwrap();
        store.focus(Some(first));
        let current = store.focused_text_target().unwrap();
        assert_eq!(store.route_prepared_text(current, "🦀"), Ok(1));
        assert_eq!(store.route_prepared_text(old, "late"), Err(TextQueueError::FocusChanged));
        assert_eq!(store.route_prepared_text(other, "peer"), Err(TextQueueError::FocusChanged));
        assert_eq!(store.pop_focused_text(a, first), Some('🦀'));
        assert_eq!(store.pop_focused_text(a, first), None);
    }

    /// Cleanup and revision exhaustion retire outstanding tokens without wrapping.
    #[test]
    fn prepared_events_reject_closed_sessions_and_never_reissue_exhausted_revisions() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(3).unwrap();
        let window = store.create(owner, 1, 1).unwrap();
        store.focus(Some(window));
        let old = store.focused_text_target().unwrap();
        assert_eq!(store.end_session(owner), 1);
        let replacement = store.create(NonZeroU64::new(4).unwrap(), 1, 1).unwrap();
        store.focus(Some(replacement));
        assert_eq!(store.route_prepared_text(old, ""), Err(TextQueueError::FocusChanged));
        store.focus_revision = u64::MAX - 1;
        let last = store.focused_text_target().unwrap();
        store.focus(None);
        store.focus(Some(replacement));
        assert_eq!(store.focused_text_target(), None);
        assert_eq!(store.route_prepared_text(last, "x"), Err(TextQueueError::FocusChanged));
    }

    /// Prepared text uses the same all-or-nothing admission as normal batches.
    #[test]
    fn prepared_batches_reject_invalid_or_full_text_without_touching_old_text() {
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(5).unwrap();
        let window = store.create(owner, 1, 1).unwrap();
        store.focus(Some(window));
        let target = store.focused_text_target().unwrap();
        assert_eq!(store.route_prepared_text(target, "я"), Ok(1));
        assert_eq!(store.route_prepared_text(target, "a\n"), Err(TextQueueError::Control));
        let oversize = "z".repeat(super::super::MAX_FOCUSED_TEXT_EVENTS);
        assert_eq!(store.route_prepared_text(target, &oversize), Err(TextQueueError::Full));
        assert_eq!(store.pop_focused_text(owner, window), Some('я'));
        assert_eq!(store.pop_focused_text(owner, window), None);
    }

    /// Compositor text commits that have a position keep their full Unicode order.
    #[test]
    fn positioned_batches_do_not_cross_focus_decisions() {
        use TrustedSurfaceInput::{CommittedBatch, CommittedText, Focus};
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let b = NonZeroU64::new(2).unwrap();
        let first = store.create(a, 1, 1).unwrap();
        let second = store.create(b, 1, 1).unwrap();
        assert_eq!(store.route_input(CommittedBatch("")), Ok(()));
        assert_eq!(store.route_input(CommittedBatch("ready")), Err(TextQueueError::NoFocus));
        store.route_input(Focus(Some(first))).unwrap();
        store.route_input(CommittedBatch("xя")).unwrap();
        assert_eq!(store.pop_focused_text(a, first), Some('x'));
        store.route_input(Focus(Some(second))).unwrap();
        store.route_input(CommittedText('!')).unwrap();
        store.route_input(CommittedBatch("e\u{301}🦀")).unwrap();
        assert_eq!(store.pop_focused_text(a, first), None);
        for expected in ['!', 'e', '\u{301}', '🦀'] {
            assert_eq!(store.pop_focused_text(b, second), Some(expected));
        }
        assert_eq!(store.pop_focused_text(b, second), None);
    }

    /// A rejected positioned commit cannot partially fill or reorder the queue.
    #[test]
    fn positioned_batches_reject_partial_commits() {
        use TrustedSurfaceInput::{CommittedBatch, CommittedText, Focus};
        let mut store = SurfaceStore::default();
        let owner = NonZeroU64::new(1).unwrap();
        let surface = store.create(owner, 1, 1).unwrap();
        store.route_input(Focus(Some(surface))).unwrap();
        store.route_input(CommittedText('я')).unwrap();
        let long = "x".repeat(super::super::MAX_FOCUSED_TEXT_EVENTS);
        assert_eq!(store.route_input(CommittedBatch(&long)), Err(TextQueueError::Full));
        assert_eq!(store.route_input(CommittedBatch("a\nb")), Err(TextQueueError::Control));
        store.route_input(CommittedBatch("д")).unwrap();
        assert_eq!(store.pop_focused_text(owner, surface), Some('я'));
        assert_eq!(store.pop_focused_text(owner, surface), Some('д'));
        assert_eq!(store.pop_focused_text(owner, surface), None);
    }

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
