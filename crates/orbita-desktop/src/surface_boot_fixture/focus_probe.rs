//! Synthetic compositor input on the isolated boot fixture only.

mod mailbox;

use self::mailbox::{Mailbox, ShortDestination, StageError};
use super::BootFixture;
use crate::sdk_surfaces::{OrderedReadError, ReadSequenceError, TrustedSurfaceInput};

impl BootFixture {
    /// Verify focus-scoped read behavior for this live diagnostic surface.
    ///
    /// Uses synthetic text and fixed host-only buffers; no actual keyboard,
    /// process copy or guest pointer is involved. Returns `true` on exact
    /// UTF-8 delivery, atomic short-buffer retry and cancellation of stale reads.
    /// No focus or queued text remains. Returns `false` on a reclaimed fixture.
    ///
    /// ```
    /// use core::num::NonZeroU64;
    /// use orbita_desktop::surface_boot_fixture::{BootFixture, PIXELS};
    /// let mut test = BootFixture::from_indices(NonZeroU64::MIN, &[b'0'; PIXELS]).unwrap();
    /// assert!(test.verify_isolated_focus_read());
    /// assert_eq!(test.reclaim(), 1);
    /// assert!(!test.verify_isolated_focus_read());
    /// ```
    pub fn verify_isolated_focus_read(&mut self) -> bool {
        if self.store.focused().is_some() || self.pixels().is_none() {
            return false;
        }
        let verified = self.run_synthetic_focus_read().is_some();
        self.store.focus(None);
        verified
    }

    /// Exercise consecutive focus periods and two ordered reads on this tile.
    /// Returns None if any invariant differs from the boot proof.
    fn run_synthetic_focus_read(&mut self) -> Option<()> {
        let store = &mut self.store;
        store.focus(Some(self.id));
        let old_focus = store.focused_text_target()?;
        let mut mailbox = Mailbox::default();
        mailbox.sync(Some(old_focus));
        mailbox.stage(old_focus, b"Z").ok()?;
        let old = store.reserve_ordered_text_read()?;
        store.route_input(TrustedSurfaceInput::CommittedBatch("old")).ok()?;
        store.focus(None);
        store.focus(Some(self.id));
        let focus = store.focused_text_target()?;
        mailbox.sync(Some(focus));
        let mut destination = [0xa5; 4];
        if mailbox.copy_into(old_focus, &mut destination) != Ok(0)
            || mailbox.copy_into(focus, &mut destination) != Ok(0)
            || destination != [0xa5; 4]
        {
            return None;
        }
        let first = store.reserve_ordered_text_read()?;
        let second = store.reserve_ordered_text_read()?;
        store.route_input(TrustedSurfaceInput::CommittedBatch("яA")).ok()?;
        let mut scratch = [0xa5; 4];
        let stale = store.finish_ordered_text_read(&old, &mut scratch, |_| Err(()));
        let out_of_order = store.finish_ordered_text_read(&second, &mut scratch, |_| Err(()));
        if stale != Err(OrderedReadError::Sequence(ReadSequenceError::FocusChanged))
            || out_of_order != Err(OrderedReadError::Sequence(ReadSequenceError::WaitForEarlier))
            || scratch != [0xa5; 4]
        {
            return None;
        }
        let utf8 = store.finish_ordered_text_read(&first, &mut scratch[..2], |p|
            mailbox.stage(focus, p)
        ).ok()?;
        // A busy receiver must leave the second ticket and queued byte intact.
        if store.finish_ordered_text_read(&second, &mut scratch[..1], |p|
            mailbox.stage(focus, p)
        ) != Err(OrderedReadError::Receiver(StageError::Full)) {
            return None;
        }
        if utf8 != 2
            || mailbox.copy_into(focus, &mut destination[..1])
                != Err(ShortDestination { required: 2 })
            || destination != [0xa5; 4]
            || mailbox.copy_into(focus, &mut destination) != Ok(2)
            || &destination[..2] != "я".as_bytes()
            || destination[2..] != [0xa5; 2]
        {
            return None;
        }
        let ascii = store.finish_ordered_text_read(&second, &mut scratch[..1], |p|
            mailbox.stage(focus, p)
        ).ok()?;
        destination.fill(0xa5);
        if ascii != 1
            || mailbox.copy_into(focus, &mut destination) != Ok(1)
            || destination != [b'A', 0xa5, 0xa5, 0xa5]
        {
            return None;
        }
        (mailbox.copy_into(focus, &mut destination) == Ok(0)
            && destination == [b'A', 0xa5, 0xa5, 0xa5]
            && store.pop_focused_text(self.owner, self.id).is_none())
            .then_some(())
    }
}
