//! Bounded reservation order for deferred, compositor-owned text reads.

use super::{FocusedTextTarget, PreparedTextDeliveryError, SurfaceStore};

const MAX_OUTSTANDING: u64 = 4;

/// Identifies one reserved read in a continuous focus period.
/// Return it only to the store that issued it. This is not a guest handle.
#[derive(Debug)]
pub struct TextReadTicket {
    focus: FocusedTextTarget,
    sequence: u64,
}

/// Failure before an ordered request can consume bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadSequenceError {
    /// The issuing focus period has ended.
    FocusChanged,
    /// An earlier reserved read has not yet finished or been cancelled.
    WaitForEarlier,
    /// This reservation has already finished or been cancelled.
    AlreadyFinished,
    /// No corresponding sequence was issued in this store.
    Unissued,
}

/// Failure of an ordered text delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderedReadError<E> {
    /// The ticket is not currently eligible.
    Sequence(ReadSequenceError),
    /// The receiver declined the prefix; the ticket and bytes are still pending.
    Receiver(E),
}

#[derive(Default)]
pub(super) struct ReadOrder {
    next: u64,
    issued: u64,
}

impl SurfaceStore {
    /// Reserve the next read for the current focus.
    ///
    /// Returns `None` without active focus, with four unfinished reservations,
    /// or at counter exhaustion. No allocation or text snapshot is made.
    /// Finish or cancel every ticket, or let a focus change invalidate it.
    pub fn reserve_ordered_text_read(&mut self) -> Option<TextReadTicket> {
        let focus = self.focused_text_target()?;
        let sequence = self.ordered_reads.issued;
        if sequence - self.ordered_reads.next >= MAX_OUTSTANDING {
            return None;
        }
        self.ordered_reads.issued = sequence.checked_add(1)?;
        Some(TextReadTicket { focus, sequence })
    }

    /// Finish the earliest reservation, copying whole UTF-8 scalars to
    /// kernel-owned `scratch` and then calling `deliver` with that prefix.
    ///
    /// Validates `ticket` before either side effect. Returns the byte count;
    /// zero retires the request without consuming bytes or invoking a receiver.
    /// A receiver error keeps the ticket and every byte available for retry.
    /// Ordering applies to reads reserved through this interface only.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::{OrderedReadError, ReadSequenceError, SurfaceStore};
    /// let mut store = SurfaceStore::default();
    /// let surface = store.create(NonZeroU64::new(1).unwrap(), 1, 1).unwrap();
    /// store.focus(Some(surface));
    /// let first = store.reserve_ordered_text_read().unwrap();
    /// let second = store.reserve_ordered_text_read().unwrap();
    /// let mut scratch = [0; 4];
    /// assert_eq!(
    ///     store.finish_ordered_text_read(&second, &mut scratch, |_| Ok::<(), ()>(())),
    ///     Err(OrderedReadError::Sequence(ReadSequenceError::WaitForEarlier))
    /// );
    /// assert_eq!(store.cancel_ordered_text_read(&first), Ok(()));
    /// assert_eq!(store.finish_ordered_text_read(&second, &mut scratch, |_| Ok::<(), ()>(())), Ok(0));
    /// ```
    pub fn finish_ordered_text_read<E>(
        &mut self,
        ticket: &TextReadTicket,
        scratch: &mut [u8],
        deliver: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<usize, OrderedReadError<E>> {
        self.check_text_read(ticket).map_err(OrderedReadError::Sequence)?;
        let count = self.try_deliver_prepared_text_utf8(ticket.focus, scratch, deliver)
            .map_err(|error| match error {
                PreparedTextDeliveryError::FocusChanged => OrderedReadError::Sequence(ReadSequenceError::FocusChanged),
                PreparedTextDeliveryError::Receiver(error) => OrderedReadError::Receiver(error),
            })?;
        self.ordered_reads.next += 1;
        Ok(count)
    }

    /// Retire the earliest `ticket` without consuming or inspecting text.
    /// A stale, repeated or later request fails without changing the order.
    pub fn cancel_ordered_text_read(&mut self, ticket: &TextReadTicket) -> Result<(), ReadSequenceError> {
        self.check_text_read(ticket)?;
        self.ordered_reads.next += 1;
        Ok(())
    }

    /// Validate the ticket's focus and position before a read or cancellation.
    fn check_text_read(&self, ticket: &TextReadTicket) -> Result<(), ReadSequenceError> {
        if self.focused_text_target() != Some(ticket.focus) {
            return Err(ReadSequenceError::FocusChanged);
        }
        if ticket.sequence >= self.ordered_reads.issued {
            return Err(ReadSequenceError::Unissued);
        }
        use core::cmp::Ordering;
        match ticket.sequence.cmp(&self.ordered_reads.next) {
            Ordering::Less => Err(ReadSequenceError::AlreadyFinished),
            Ordering::Greater => Err(ReadSequenceError::WaitForEarlier),
            Ordering::Equal => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk_surfaces::TrustedSurfaceInput;
    use core::num::NonZeroU64;

    fn focused_fixture() -> (SurfaceStore, super::super::SurfaceId) {
        let mut store = SurfaceStore::default();
        let surface = store.create(NonZeroU64::new(1).unwrap(), 1, 1).unwrap();
        store.focus(Some(surface));
        (store, surface)
    }

    #[test]
    fn preserves_order_on_late_completion_rejection_and_repeat() {
        let (mut store, _) = focused_fixture();
        let first = store.reserve_ordered_text_read().unwrap();
        let second = store.reserve_ordered_text_read().unwrap();
        store.route_input(TrustedSurfaceInput::CommittedBatch("яb")).unwrap();
        let mut scratch = [0xa5; 2];
        assert_eq!(
            store.finish_ordered_text_read(&second, &mut scratch, |_| panic!("out of order")),
            Err(OrderedReadError::<()>::Sequence(ReadSequenceError::WaitForEarlier))
        );
        assert_eq!(scratch, [0xa5; 2]);
        assert_eq!(
            store.finish_ordered_text_read(&first, &mut scratch, |_| Err("try again")),
            Err(OrderedReadError::Receiver("try again"))
        );
        assert_eq!(store.finish_ordered_text_read(&first, &mut scratch, |s| {
            assert_eq!(s, "я".as_bytes()); Ok::<(), ()>(())
        }), Ok(2));
        assert_eq!(store.cancel_ordered_text_read(&first), Err(ReadSequenceError::AlreadyFinished));
        assert_eq!(store.finish_ordered_text_read(&second, &mut scratch, |s| {
            assert_eq!(s, b"b"); Ok::<(), ()>(())
        }), Ok(1));
    }

    #[test]
    fn caps_reservations_and_retires_them_on_focus_change() {
        let (mut store, surface) = focused_fixture();
        let first = store.reserve_ordered_text_read().unwrap();
        let second = store.reserve_ordered_text_read().unwrap();
        assert!(store.reserve_ordered_text_read().is_some());
        assert!(store.reserve_ordered_text_read().is_some());
        assert!(store.reserve_ordered_text_read().is_none());
        assert_eq!(store.cancel_ordered_text_read(&second), Err(ReadSequenceError::WaitForEarlier));
        store.focus(Some(surface));
        assert_eq!(store.cancel_ordered_text_read(&first), Ok(()));
        assert!(store.reserve_ordered_text_read().is_some());
        store.focus(None);
        assert!(store.reserve_ordered_text_read().is_none());
        store.focus(Some(surface));
        let current = store.reserve_ordered_text_read().unwrap();
        assert_eq!(store.cancel_ordered_text_read(&second), Err(ReadSequenceError::FocusChanged));
        assert_eq!(store.cancel_ordered_text_read(&current), Ok(()));
    }

    #[test]
    fn a_ticket_from_a_store_with_no_matching_reservation_cannot_advance_it() {
        let (mut issuer, _) = focused_fixture();
        let ticket = issuer.reserve_ordered_text_read().unwrap();
        let (mut other, _) = focused_fixture();
        assert_eq!(other.cancel_ordered_text_read(&ticket), Err(ReadSequenceError::Unissued));
        let local = other.reserve_ordered_text_read().unwrap();
        assert_eq!(other.cancel_ordered_text_read(&local), Ok(()));
    }

    #[test]
    fn an_empty_or_short_read_is_completed_without_consuming_text() {
        let (mut store, _) = focused_fixture();
        let first = store.reserve_ordered_text_read().unwrap();
        store.route_input(TrustedSurfaceInput::CommittedBatch("я")).unwrap();
        assert_eq!(store.finish_ordered_text_read(&first, &mut [0; 1], |_| panic!("partial scalar")),
            Ok::<usize, OrderedReadError<()>>(0));
        let next = store.reserve_ordered_text_read().unwrap();
        assert_eq!(store.finish_ordered_text_read(&next, &mut [0; 2], |p| {
            assert_eq!(p, "я".as_bytes()); Ok::<(), ()>(())
        }), Ok(2));
    }
}
