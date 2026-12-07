//! Prototype of trusted composition-side backing storage.
//!
//! The only kernel integration is a compile-time boot fixture. No public
//! syscall may use this store yet. Identity comes from the trusted caller.

mod input;
mod ordered_reads;
mod text_inbox;

pub use self::input::{FocusedTextTarget, PreparedTextDeliveryError, TrustedSurfaceInput};
pub use self::ordered_reads::{OrderedReadError, ReadSequenceError, TextReadTicket};

use alloc::vec::Vec;
use core::num::NonZeroU64;
use orbita_abi::surface_draft::{LayoutError, MAX_SURFACE_EDGE, Tile, plan_upload};

use self::text_inbox::TextInbox;

const MAX_SURFACES: usize = 16;
const MAX_PER_OWNER: usize = 4;
const OWNER_BYTES: usize = 8 * 1024 * 1024;
const TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// Maximum pending committed Unicode scalars for the focused surface.
pub const MAX_FOCUSED_TEXT_EVENTS: usize = 32;

/// Failure to enqueue committed text from the trusted compositor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextQueueError {
    /// No live surface is focused.
    NoFocus,
    /// The effective focus changed and text has no exact event ordering.
    FocusChanged,
    /// The input is a control scalar, not committed text.
    Control,
    /// The queue is full; earlier unconsumed text was kept.
    Full,
}

/// Trusted identity of one live execution generation, not a user-supplied PID.
pub type SurfaceOwner = NonZeroU64;

/// Opaque token issued by one store. Tokens are never reassigned in that store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceId(NonZeroU64);

/// An allocation, lookup or upload failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SurfaceError {
    /// Surface dimensions are empty or exceed the prototype limit.
    InvalidSize,
    /// The token has no surface for this owner.
    Missing,
    /// A slot, memory or token budget would be exceeded.
    Limit,
    /// The supplied pixel update does not fit the allowed geometry.
    Upload(LayoutError),
}

struct Surface {
    id: SurfaceId,
    owner: SurfaceOwner,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

/// Zero-initialized opaque BGRX buffers, scoped to trusted owners.
#[derive(Default)]
pub struct SurfaceStore {
    surfaces: Vec<Surface>,
    // None before any allocation. Once Some, this is the last issued token.
    issued: Option<NonZeroU64>,
    focused: Option<SurfaceId>,
    // u64::MAX retires deferred targets rather than ever reusing a revision.
    focus_revision: u64,
    ordered_reads: ordered_reads::ReadOrder,
    text: TextInbox,
}

impl SurfaceStore {
    /// Allocate a blank packed BGRX surface, respecting both quotas.
    ///
    /// Returns a new opaque handle. No state changes on invalid geometry,
    /// capacity failure or allocator failure. The owner is supplied by the host.
    pub fn create(
        &mut self, owner: SurfaceOwner, width: u32, height: u32,
    ) -> Result<SurfaceId, SurfaceError> {
        if width == 0 || height == 0 || width > MAX_SURFACE_EDGE || height > MAX_SURFACE_EDGE {
            return Err(SurfaceError::InvalidSize);
        }
        let length = (width * height * 4) as usize;
        let mut owner_count = 0;
        let mut owner_bytes = 0;
        let mut total = 0;
        for surface in &self.surfaces {
            total += surface.bytes.len();
            if surface.owner == owner {
                owner_count += 1;
                owner_bytes += surface.bytes.len();
            }
        }
        if self.surfaces.len() >= MAX_SURFACES || owner_count >= MAX_PER_OWNER
            || owner_bytes + length > OWNER_BYTES || total + length > TOTAL_BYTES
        {
            return Err(SurfaceError::Limit);
        }
        let next = self.issued.map_or(Some(1), |id| id.get().checked_add(1))
            .and_then(NonZeroU64::new).ok_or(SurfaceError::Limit)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).map_err(|_| SurfaceError::Limit)?;
        self.surfaces.try_reserve(1).map_err(|_| SurfaceError::Limit)?;
        bytes.resize(length, 0);
        let id = SurfaceId(next);
        self.surfaces.push(Surface { id, owner, width, height, bytes });
        self.issued = Some(next);
        Ok(id)
    }

    /// Copy one validated tile from a kernel-owned staging buffer.
    ///
    /// A rejected upload preserves every previous byte. This does not publish
    /// a frame; a future presentation transaction owns that decision.
    pub fn upload(
        &mut self, owner: SurfaceOwner, id: SurfaceId, tile: Tile, pitch: u32, source: &[u8],
    ) -> Result<(), SurfaceError> {
        let surface = self.surfaces.iter_mut()
            .find(|entry| entry.id == id && entry.owner == owner).ok_or(SurfaceError::Missing)?;
        let available = u32::try_from(source.len()).unwrap_or(u32::MAX);
        let plan = plan_upload(surface.width, surface.height, tile, pitch, available)
            .map_err(SurfaceError::Upload)?;
        for row in 0..plan.rows() {
            let (src, dst) = plan.row(row).expect("validated row index");
            surface.bytes[dst.start as usize..dst.end as usize]
                .copy_from_slice(&source[src.start as usize..src.end as usize]);
        }
        Ok(())
    }

    /// Borrow a surface for the authorized owner; never exposes another owner's bytes.
    pub fn pixels(&self, owner: SurfaceOwner, id: SurfaceId) -> Option<&[u8]> {
        self.surfaces.iter().find(|entry| entry.id == id && entry.owner == owner)
            .map(|entry| entry.bytes.as_slice())
    }

    /// Change focus from the compositor. An unknown token clears focus.
    ///
    /// A different surface clears pending text even for the same owner.
    /// Refocusing the same surface preserves pending text. The guest ABI
    /// must never expose a direct global focus setter.
    pub fn focus(&mut self, id: Option<SurfaceId>) {
        let next = id.filter(|id| self.surfaces.iter().any(|entry| entry.id == *id));
        if next != self.focused {
            self.text.clear();
            self.ordered_reads = ordered_reads::ReadOrder::default();
            self.focus_revision = self.focus_revision.saturating_add(1);
            self.focused = next;
        }
    }

    /// Return the recipient of the next focus-dependent event, if any.
    pub fn focused(&self) -> Option<(SurfaceOwner, SurfaceId)> {
        let id = self.focused?;
        self.surfaces.iter().find(|entry| entry.id == id).map(|entry| (entry.owner, id))
    }

    /// Store a decoded scalar only while a live surface is focused.
    ///
    /// Returns `Ok(())` after enqueue or the specific rejection for `text`.
    /// Used by the ordered compositor input path, not a public syscall.
    fn queue_focused_text(&mut self, text: char) -> Result<(), TextQueueError> {
        if text.is_control() {
            return Err(TextQueueError::Control);
        }
        if self.focused.is_none() {
            return Err(TextQueueError::NoFocus);
        }
        self.text.push(text)
    }

    /// Dequeue the oldest scalar only for the currently focused surface.
    ///
    /// `owner: SurfaceOwner` is the trusted execution generation;
    /// `id: SurfaceId` is the recipient's handle. Returns `None` for
    /// an empty queue or any mismatch without consuming another owner's text.
    pub fn pop_focused_text(&mut self, owner: SurfaceOwner, id: SurfaceId) -> Option<char> {
        if self.focused() != Some((owner, id)) {
            return None;
        }
        self.text.pop()
    }

    /// Drain complete UTF-8 text for the current compositor focus.
    ///
    /// The trusted `owner: SurfaceOwner` and recipient `id: SurfaceId` must
    /// match the current focus. On mismatch the queue and `out: &mut [u8]`
    /// are untouched. With the right recipient, returns the number of bytes
    /// copied. A buffer too short for the next scalar leaves it queued.
    /// This helper takes kernel-owned memory only; it does not read or
    /// validate guest pointers or register a syscall.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::SurfaceStore;
    /// let mut store = SurfaceStore::default();
    /// let owner = NonZeroU64::new(1).unwrap();
    /// let id = store.create(owner, 1, 1).unwrap();
    /// store.focus(Some(id));
    /// store.route_frame_text(&[], "я").unwrap();
    /// assert_eq!(store.drain_focused_text_utf8(owner, id, &mut [0; 1]), 0);
    /// let mut text = [0; 2];
    /// assert_eq!(store.drain_focused_text_utf8(owner, id, &mut text), 2);
    /// assert_eq!(&text, "я".as_bytes());
    /// ```
    pub fn drain_focused_text_utf8(
        &mut self, owner: SurfaceOwner, id: SurfaceId, out: &mut [u8],
    ) -> usize {
        self.try_deliver_focused_text_utf8(owner, id, out, |_| Ok::<(), core::convert::Infallible>(()))
            .unwrap_or_else(|never| match never {})
    }

    /// Deliver a bounded UTF-8 prefix, consuming it only on successful delivery.
    ///
    /// The trusted execution generation `owner` and handle `id` must match
    /// the focused surface. A mismatch, empty queue or buffer too small for
    /// the first scalar returns `Ok(0)` without invoking `deliver`.
    /// `scratch` is kernel-owned; its encoded prefix may change on failure.
    /// The trusted `deliver` receiver must validate its entire destination
    /// and either accept every byte or return its error without a partial
    /// write. On error the FIFO is unchanged. Returns bytes consumed on success.
    /// This is not a guest syscall or a substitute for validating memory.
    ///
    /// ```
    /// # use core::num::NonZeroU64;
    /// # use orbita_desktop::sdk_surfaces::SurfaceStore;
    /// let mut store = SurfaceStore::default();
    /// let owner = NonZeroU64::new(1).unwrap();
    /// let id = store.create(owner, 1, 1).unwrap();
    /// store.focus(Some(id));
    /// store.route_frame_text(&[], "я").unwrap();
    /// let mut scratch = [0; 4];
    /// let rejected = store.try_deliver_focused_text_utf8(owner, id, &mut scratch, |_| Err("destination rejected"));
    /// assert_eq!(rejected, Err("destination rejected"));
    /// assert_eq!(store.drain_focused_text_utf8(owner, id, &mut scratch), 2);
    /// ```
    pub fn try_deliver_focused_text_utf8<E>(
        &mut self, owner: SurfaceOwner, id: SurfaceId, scratch: &mut [u8],
        deliver: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<usize, E> {
        if self.focused() != Some((owner, id)) {
            return Ok(0);
        }
        self.text.try_deliver_utf8(scratch, deliver)
    }

    /// Drop a surface and clear focus if it was active.
    pub fn close(&mut self, owner: SurfaceOwner, id: SurfaceId) -> Result<(), SurfaceError> {
        let index = self.surfaces.iter().position(|entry| entry.id == id && entry.owner == owner)
            .ok_or(SurfaceError::Missing)?;
        self.surfaces.swap_remove(index);
        if self.focused == Some(id) {
            self.focus(None);
        }
        Ok(())
    }

    /// Drop all surfaces of a finished or faulted session.
    ///
    /// Returns the number of surfaces reclaimed. Closing the focused lifetime
    /// also discards pending text; external presentation state is separate.
    pub fn end_session(&mut self, owner: SurfaceOwner) -> usize {
        if self.focused().is_some_and(|(active, _)| active == owner) {
            self.focus(None);
        }
        let before = self.surfaces.len();
        self.surfaces.retain(|entry| entry.owner != owner);
        before - self.surfaces.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_cannot_touch_each_others_surfaces_and_exit_reclaims_focus() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(11).unwrap();
        let b = NonZeroU64::new(12).unwrap();
        let first = store.create(a, 4, 3).unwrap();
        let other = store.create(b, 2, 2).unwrap();
        let tile = Tile { x: 1, y: 1, width: 2, height: 2 };
        let pixels: Vec<u8> = (1..=20).collect();
        assert_eq!(store.upload(b, first, tile, 12, &pixels), Err(SurfaceError::Missing));
        assert!(store.pixels(b, first).is_none());
        assert_eq!(store.close(b, first), Err(SurfaceError::Missing));
        assert_eq!(store.upload(a, first, tile, 12, &pixels[..19]),
                   Err(SurfaceError::Upload(LayoutError::ShortSource)));
        assert!(store.pixels(a, first).unwrap().iter().all(|&byte| byte == 0));
        store.upload(a, first, tile, 12, &pixels).unwrap();
        let backing = store.pixels(a, first).unwrap();
        assert_eq!(&backing[20..28], &pixels[..8]);
        assert_eq!(&backing[36..44], &pixels[12..20]);
        assert!(backing[28..36].iter().all(|&byte| byte == 0));
        store.focus(Some(first));
        assert_eq!(store.focused(), Some((a, first)));
        assert_eq!(store.end_session(a), 1);
        assert_eq!(store.focused(), None);
        assert!(store.pixels(a, first).is_none());
        assert_eq!(store.pixels(b, other).unwrap().len(), 16);
        let reopened = store.create(a, 4, 3).unwrap();
        assert_ne!(first, reopened);
        assert_eq!(store.close(a, first), Err(SurfaceError::Missing));
    }

    #[test]
    fn committed_text_is_scoped_to_live_focus_and_cleared_on_focus_change() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(11).unwrap();
        let b = NonZeroU64::new(12).unwrap();
        let first = store.create(a, 1, 1).unwrap();
        let alternate = store.create(a, 1, 1).unwrap();
        let second = store.create(b, 1, 1).unwrap();
        assert_eq!(store.queue_focused_text('x'), Err(TextQueueError::NoFocus));
        store.focus(Some(first));
        assert_eq!(store.queue_focused_text('\u{1b}'), Err(TextQueueError::Control));
        store.queue_focused_text('я').unwrap();
        store.focus(Some(first));
        assert_eq!(store.pop_focused_text(b, first), None);
        assert_eq!(store.pop_focused_text(a, alternate), None);
        assert_eq!(store.pop_focused_text(a, first), Some('я'));
        store.queue_focused_text('1').unwrap();
        store.focus(Some(alternate));
        assert_eq!(store.pop_focused_text(a, alternate), None);
        store.queue_focused_text('2').unwrap();
        store.focus(Some(second));
        assert_eq!(store.pop_focused_text(b, second), None);
        store.queue_focused_text('3').unwrap();
        assert_eq!(store.end_session(a), 2);
        assert_eq!(store.pop_focused_text(b, second), Some('3'));
        store.queue_focused_text('4').unwrap();
        assert_eq!(store.end_session(b), 1);
        let next = store.create(b, 1, 1).unwrap();
        store.focus(Some(next));
        assert_eq!(store.pop_focused_text(b, next), None);
        store.queue_focused_text('5').unwrap();
        store.close(b, next).unwrap();
        store.focus(Some(next));
        assert_eq!(store.queue_focused_text('x'), Err(TextQueueError::NoFocus));
    }

    #[test]
    fn focused_text_queue_is_fifo_bounded_and_wraps_without_loss() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let id = store.create(a, 1, 1).unwrap();
        store.focus(Some(id));
        let expected = |i: usize| char::from(b'a' + (i % 26) as u8);
        for i in 0..MAX_FOCUSED_TEXT_EVENTS {
            assert_eq!(store.queue_focused_text(expected(i)), Ok(()));
        }
        assert_eq!(store.queue_focused_text('!'), Err(TextQueueError::Full));
        for i in 0..7 {
            assert_eq!(store.pop_focused_text(a, id), Some(expected(i)));
        }
        for i in MAX_FOCUSED_TEXT_EVENTS..MAX_FOCUSED_TEXT_EVENTS + 7 {
            store.queue_focused_text(expected(i)).unwrap();
        }
        for i in 7..MAX_FOCUSED_TEXT_EVENTS + 7 {
            assert_eq!(store.pop_focused_text(a, id), Some(expected(i)));
        }
        assert_eq!(store.pop_focused_text(a, id), None);
    }

    #[test]
    fn enforces_a_separate_memory_budget_for_each_owner_and_the_desktop() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        let b = NonZeroU64::new(2).unwrap();
        let c = NonZeroU64::new(3).unwrap();
        store.create(a, 2048, 1024).unwrap();
        assert_eq!(store.create(a, 1, 1), Err(SurfaceError::Limit));
        let second = store.create(b, 2048, 1024).unwrap();
        assert_eq!(store.create(c, 1, 1), Err(SurfaceError::Limit));
        assert_eq!(store.end_session(a), 1);
        assert!(store.create(c, 1, 1).is_ok());
        assert_eq!(store.pixels(b, second).unwrap().len(), OWNER_BYTES);
    }

    #[test]
    fn limits_small_surfaces_by_owner_and_releases_owned_slots_only() {
        let mut store = SurfaceStore::default();
        let a = NonZeroU64::new(1).unwrap();
        assert_eq!(store.create(a, 0, 3), Err(SurfaceError::InvalidSize));
        assert_eq!(store.create(a, 2048, 2048), Err(SurfaceError::Limit));
        for raw in 1..=4 {
            let owner = NonZeroU64::new(raw).unwrap();
            for _ in 0..4 { store.create(owner, 2, 2).unwrap(); }
            assert_eq!(store.create(owner, 2, 2), Err(SurfaceError::Limit));
        }
        let b = NonZeroU64::new(5).unwrap();
        assert_eq!(store.create(b, 2, 2), Err(SurfaceError::Limit));
        assert_eq!(store.end_session(a), 4);
        assert!(store.create(b, 2, 2).is_ok());
    }
}
