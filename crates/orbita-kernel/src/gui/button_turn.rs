//! Move the regular local turn across layout only for an isolated button
//! edge. A reservation neither routes an event nor grants activation.

/// Identity of one candidate transition. The event stays in the mailbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Button {
    pub(crate) owner: u32,
    pub(crate) window: u64,
    pub(crate) down: bool,
}

/// Track a single ordinary poll and transfer its result to the next sync.
#[derive(Default)]
pub(crate) struct Turn<T> {
    reserved: Option<Button>,
    declined: bool,
    // A continuing process returns None. That is still a completed poll:
    // sync_windows must consume its output before another admission.
    posted: Option<T>,
}

impl<T: Default> Turn<T> {
    /// Some replaces the normal poll. Skip it once for an input reservation
    /// or return the actual completion from a preceding post-layout poll.
    pub(crate) fn before(&mut self, candidate: Option<Button>) -> Option<T> {
        // A rejected target or interrupted layout cannot repeatedly
        // postpone a regular poll, even under a stream of button edges.
        let interrupted = self.reserved.take().is_some();
        if core::mem::take(&mut self.declined) || interrupted {
            return None;
        }
        if self.posted.is_some() {
            return self.posted.take();
        }
        self.reserved = candidate;
        candidate.map(|_| T::default())
    }

    /// Layout must revalidate a selected button after routing.
    pub(crate) fn reserved(&self) -> bool {
        self.reserved.is_some()
    }

    /// Recheck the routed event without consuming it. The normal scheduler
    /// remains the sole owner of bridge exchange, grants and process entry.
    pub(crate) fn after(&mut self, routed: Option<Button>, poll: impl FnOnce(Button) -> T) {
        if let Some(edge) = self.reserved.take() {
            if Some(edge) == routed {
                self.posted = Some(poll(edge));
            } else {
                self.declined = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESS: Button = Button {
        owner: 7,
        window: 13,
        down: true,
    };
    const RELEASE: Button = Button {
        down: false,
        ..PRESS
    };

    #[test]
    fn one_poll_only_and_one_sync_even_without_a_process_exit() {
        for edge in [PRESS, RELEASE] {
            for result in [None, Some((13, 0)), Some((13, 139))] {
                let mut turn = Turn::default();
                let mut count = 0;
                assert_eq!(turn.before(Some(edge)), Some(None));
                assert!(turn.reserved());
                turn.after(Some(edge), |actual| {
                    assert_eq!(actual, edge);
                    count += 1;
                    result
                });
                turn.after(Some(edge), |_| panic!("duplicate admission"));
                assert_eq!(turn.before(Some(RELEASE)), Some(result));
                assert!(!turn.reserved());
                assert_eq!(turn.before(None), None);
                assert_eq!(count, 1);
            }
        }
    }

    #[test]
    fn changed_focus_owner_close_or_an_older_action_cannot_receive_a_reserved_turn() {
        for wrong in [
            Some(Button { owner: 8, ..PRESS }),
            Some(Button {
                window: 14,
                ..PRESS
            }),
            Some(RELEASE),
            None,
        ] {
            let mut turn = Turn::<Option<u32>>::default();
            assert_eq!(turn.before(Some(PRESS)), Some(None));
            turn.after(wrong, |_| panic!("wrong target"));
            turn.after(Some(PRESS), |_| panic!("stale match"));
            assert!(!turn.reserved());
            assert_eq!(turn.before(Some(RELEASE)), None);
            assert_eq!(turn.before(Some(PRESS)), Some(None));
        }
    }

    #[test]
    fn an_interrupted_layout_never_replays_a_queued_intention() {
        let mut turn = Turn::<Option<u32>>::default();
        assert_eq!(turn.before(Some(PRESS)), Some(None));
        assert_eq!(turn.before(None), None);
        turn.after(Some(PRESS), |_| panic!("stale admission"));
        assert_eq!(turn.before(Some(RELEASE)), Some(None));
        turn.after(Some(RELEASE), |_| Some(5));
        assert_eq!(turn.before(None), Some(Some(5)));
        assert_eq!(turn.before(None), None);
    }
}
