//! Synthetic compositor input on the isolated boot fixture only.

use super::BootFixture;
use crate::sdk_surfaces::{OrderedReadError, ReadSequenceError, TrustedSurfaceInput};

impl BootFixture {
    /// Verify focus-scoped read behavior for this live diagnostic surface.
    ///
    /// Uses synthetic text and a four-byte host scratch buffer; no actual
    /// keyboard, process copy or guest pointer is involved. Returns `true`
    /// on exact UTF-8 delivery and successful cancellation of stale reads.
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
        let old = store.reserve_ordered_text_read()?;
        store.route_input(TrustedSurfaceInput::CommittedBatch("old")).ok()?;
        store.focus(None);
        store.focus(Some(self.id));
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
            (p == "я".as_bytes()).then_some(()).ok_or(())
        ).ok()?;
        let ascii = store.finish_ordered_text_read(&second, &mut scratch[..1], |p|
            (p == b"A").then_some(()).ok_or(())
        ).ok()?;
        (utf8 == 2 && ascii == 1 && store.pop_focused_text(self.owner, self.id).is_none())
            .then_some(())
    }
}
