//! A private mailbox used by the pinned boot diagnostic, not a guest ABI.
use crate::sdk_surfaces::FocusedTextTarget;

const MAX_SCALAR_BYTES: usize = 4;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum StageError {
    FocusChanged,
    Full,
    InvalidScalar,
}

/// A private host destination could not fit the entire pending scalar.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct ShortDestination {
    /// UTF-8 bytes required to retry without truncation.
    pub(super) required: usize,
}

/// Owned encoding of exactly one non-control Unicode scalar.
struct Scalar {
    bytes: [u8; MAX_SCALAR_BYTES],
    len: usize,
}

impl Scalar {
    /// Borrow the complete scalar, excluding zeroed backing storage.
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// One bounded output slot tied to a trusted store's current focus period.
/// The private diagnostic never stores a process pointer or receives a guest ID.
#[derive(Default)]
pub(super) struct Mailbox {
    scope: Option<FocusedTextTarget>,
    pending: Option<Scalar>,
}

impl Mailbox {
    /// Reconcile with the current focus revision captured from the same store.
    /// On transition or revocation the previous scalar is no longer available.
    pub(super) fn sync(&mut self, current: Option<FocusedTextTarget>) {
        if current != self.scope {
            self.pending = None;
            self.scope = current;
        }
    }

    /// Stage a full UTF-8 scalar for `target`. An invalid, stale or blocked
    /// batch does not replace the already buffered text.
    pub(super) fn stage(
        &mut self, target: FocusedTextTarget, input: &[u8],
    ) -> Result<(), StageError> {
        if self.scope != Some(target) {
            return Err(StageError::FocusChanged);
        }
        if self.pending.is_some() {
            return Err(StageError::Full);
        }
        if input.is_empty() || input.len() > MAX_SCALAR_BYTES {
            return Err(StageError::InvalidScalar);
        }
        let mut scalars = core::str::from_utf8(input)
            .map_err(|_| StageError::InvalidScalar)?
            .chars();
        if !scalars.next().is_some_and(|scalar| !scalar.is_control()) || scalars.next().is_some() {
            return Err(StageError::InvalidScalar);
        }
        let mut bytes = [0; MAX_SCALAR_BYTES];
        bytes[..input.len()].copy_from_slice(input);
        self.pending = Some(Scalar { bytes, len: input.len() });
        Ok(())
    }

    /// Copy exactly one scalar to a host-owned destination and consume it.
    /// A stale receiver and an empty mailbox return zero without writes.
    /// A short destination receives nothing and preserves the pending scalar.
    pub(super) fn copy_into(
        &mut self,
        target: FocusedTextTarget,
        destination: &mut [u8],
    ) -> Result<usize, ShortDestination> {
        if self.scope != Some(target) {
            return Ok(0);
        }
        let Some(scalar) = self.pending.as_ref() else {
            return Ok(0);
        };
        let bytes = scalar.as_bytes();
        let required = bytes.len();
        let prefix = destination
            .get_mut(..required)
            .ok_or(ShortDestination { required })?;
        prefix.copy_from_slice(bytes);
        self.pending = None;
        Ok(required)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk_surfaces::SurfaceStore;
    use core::num::NonZeroU64;

    #[test]
    fn rejects_invalid_or_multi_scalar_values_without_leaving_content() {
        let mut store = SurfaceStore::default();
        let window = store.create(NonZeroU64::MIN, 1, 1).unwrap();
        store.focus(Some(window));
        let focus = store.focused_text_target().unwrap();
        let mut mailbox = Mailbox::default();
        mailbox.sync(Some(focus));
        for invalid in [&b""[..], b"AA", b"ABCDE", b"\0", &[0xf0, 0x9f], &[0xff]] {
            assert_eq!(mailbox.stage(focus, invalid), Err(StageError::InvalidScalar));
            assert_eq!(mailbox.copy_into(focus, &mut [0; 4]), Ok(0));
        }
        assert_eq!(mailbox.stage(focus, "🌿".as_bytes()), Ok(()));
        assert_eq!(mailbox.stage(focus, b"A"), Err(StageError::Full));
        mailbox.sync(Some(focus));
        let mut destination = [0xa5; 6];
        for length in 0..4 {
            assert_eq!(
                mailbox.copy_into(focus, &mut destination[..length]),
                Err(ShortDestination { required: 4 }),
            );
            assert_eq!(destination, [0xa5; 6]);
        }
        assert_eq!(mailbox.copy_into(focus, &mut destination), Ok(4));
        assert_eq!(&destination[..4], "🌿".as_bytes());
        assert_eq!(destination[4..], [0xa5; 2]);
        assert_eq!(mailbox.copy_into(focus, &mut [0; 4]), Ok(0));
    }

    #[test]
    fn losing_focus_or_exiting_discards_the_old_owner_scalar() {
        let mut store = SurfaceStore::default();
        let window = store.create(NonZeroU64::MIN, 1, 1).unwrap();
        store.focus(Some(window));
        let old = store.focused_text_target().unwrap();
        let mut mailbox = Mailbox::default();
        mailbox.sync(Some(old));
        assert_eq!(mailbox.stage(old, b"A"), Ok(()));
        store.focus(None);
        store.focus(Some(window));
        let again = store.focused_text_target().unwrap();
        mailbox.sync(Some(again));
        let mut destination = [0xa5; 4];
        assert_eq!(mailbox.copy_into(old, &mut destination), Ok(0));
        assert_eq!(mailbox.copy_into(again, &mut destination), Ok(0));
        assert_eq!(destination, [0xa5; 4]);
        assert_eq!(mailbox.stage(old, b"A"), Err(StageError::FocusChanged));
        assert_eq!(mailbox.stage(again, b"B"), Ok(()));
        assert_eq!(store.end_session(NonZeroU64::MIN), 1);
        mailbox.sync(store.focused_text_target());
        let other = store.create(NonZeroU64::new(2).unwrap(), 1, 1).unwrap();
        store.focus(Some(other));
        let new = store.focused_text_target().unwrap();
        mailbox.sync(Some(new));
        assert_eq!(mailbox.copy_into(again, &mut destination), Ok(0));
        assert_eq!(mailbox.copy_into(new, &mut destination), Ok(0));
        assert_eq!(destination, [0xa5; 4]);
    }
}
