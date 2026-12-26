//! Bounded window registry, focus stamps and dock projection.

use core::num::NonZeroU64;
use super::{AppKey, Error, Handle, InputEvent, InputRejection, InputStamp, Owner, Size, Window};
use super::input::PendingInput;

/// Maximum number of live SDK windows across the desktop.
pub const MAX_WINDOWS: usize = 64;
/// Maximum windows owned by a single process lifetime.
pub const MAX_PER_OWNER: usize = 8;

/// The data needed by the initial dock grouping view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    /// Number of live windows for a trusted package key.
    pub count: usize,
    /// Package's focused window, if the desktop currently focuses it.
    pub focused: Option<Handle>,
}

/// Fixed-capacity state owned only by the trusted desktop.
///
/// A newly opened window does not steal focus. The compositor can focus
/// it explicitly; the owner can resize or close its own record. Closing
/// the focused window clears focus before a slot can be reused.
///
/// ```
/// use core::num::{NonZeroU32, NonZeroU64};
/// use orbita_desktop::window_registry::{AppKey, Owner, Registry, Size};
/// let owner = Owner { pid: NonZeroU32::new(7).unwrap(), instance: NonZeroU64::new(4).unwrap() };
/// let app = AppKey(NonZeroU32::new(1).unwrap());
/// let mut registry = Registry::default();
/// let handle = registry.open(owner, app, Size::checked(640, 480).unwrap()).unwrap();
/// assert_eq!(registry.group(app).count, 1);
/// registry.close(owner, handle).unwrap();
/// assert_eq!(registry.group(app).count, 0);
/// ```
pub struct Registry {
    slots: [Option<Window>; MAX_WINDOWS],
    generation: u64,
    focus_epoch: u64,
    focused: Option<Handle>,
    input: PendingInput,
}

impl Default for Registry {
    /// Create an empty registry with no assigned identities.
    fn default() -> Self {
        Self { slots: [None; MAX_WINDOWS], generation: 0, focus_epoch: 0, focused: None, input: PendingInput::default() }
    }
}

impl Registry {
    /// Allocate a bounded record for the authenticated `owner` and trusted
    /// `app`. Returns a new handle or a quota/counter error.
    pub fn open(&mut self, owner: Owner, app: AppKey, size: Size) -> Result<Handle, Error> {
        if self.slots.iter().flatten().filter(|w| w.owner == owner).count() >= MAX_PER_OWNER {
            return Err(Error::OwnerLimit);
        }
        let slot = self.slots.iter().position(Option::is_none).ok_or(Error::Full)?;
        let generation = self.generation.checked_add(1).and_then(NonZeroU64::new)
            .ok_or(Error::Exhausted)?;
        self.generation = generation.get();
        let handle = Handle { slot: slot as u8, generation };
        self.slots[slot] = Some(Window { handle, owner, app, size });
        Ok(handle)
    }

    /// Resolve a live window only if both slot and generation still match.
    pub fn get(&self, handle: Handle) -> Option<Window> {
        self.slots.get(usize::from(handle.slot))?.filter(|entry| entry.handle == handle)
    }

    /// Change only the caller's client dimensions. Resizing the focused
    /// window invalidates previously stamped input.
    pub fn resize(&mut self, owner: Owner, handle: Handle, size: Size) -> Result<(), Error> {
        let mut window = self.owned(owner, handle)?;
        if window.size != size {
            if self.focused == Some(handle) {
                self.bump_focus()?;
                self.input.clear();
            }
            window.size = size;
            self.slots[usize::from(handle.slot)] = Some(window);
        }
        Ok(())
    }

    /// Remove only the caller's live window.
    /// Returns an error for a stale handle or a different owner.
    pub fn close(&mut self, owner: Owner, handle: Handle) -> Result<(), Error> {
        self.owned(owner, handle)?;
        self.slots[usize::from(handle.slot)] = None;
        if self.focused == Some(handle) {
            self.focused = None;
            self.input.clear();
        }
        Ok(())
    }

    /// Remove all windows from an exiting exact process lifetime and return
    /// the number reclaimed. Repeated cleanup is harmless.
    pub fn reap(&mut self, owner: Owner) -> usize {
        let mut count = 0;
        for slot in &mut self.slots {
            let Some(window) = slot else { continue };
            if window.owner == owner {
                if self.focused == Some(window.handle) {
                    self.focused = None;
                    self.input.clear();
                }
                *slot = None;
                count += 1;
            }
        }
        count
    }

    /// Set foreground focus at the compositor boundary, not a user syscall.
    /// `None` clears it. An invalid target does not affect current focus.
    pub fn focus(&mut self, target: Option<Handle>) -> Result<(), Error> {
        if target.is_some_and(|handle| self.get(handle).is_none()) {
            return Err(Error::StaleHandle);
        }
        if self.focused != target {
            // Clearing must still succeed if the epoch is exhausted.
            if target.is_some() {
                self.bump_focus()?;
            }
            self.focused = target;
            self.input.clear();
        }
        Ok(())
    }

    /// Stamp input when it is queued; returns `None` with no focused window.
    pub fn input_stamp(&self) -> Option<InputStamp> {
        Some(InputStamp { window: self.focused?, epoch: self.focus_epoch })
    }

    /// Resolve a queued stamp only for the still-focused exact owner.
    /// Stamps from another focus, resize, window lifetime or process do not
    /// return a window.
    pub fn route_input(&self, owner: Owner, stamp: InputStamp) -> Option<Window> {
        if self.focused != Some(stamp.window) || self.focus_epoch != stamp.epoch {
            return None;
        }
        self.owned(owner, stamp.window).ok()
    }

    /// Queue one normalized `event` for the current foreground window.
    ///
    /// Only the trusted desktop input adapter calls this method. It returns
    /// `NoFocus`, `ControlCharacter` or `Full` without moving existing events.
    pub fn queue_input(&mut self, event: InputEvent) -> Result<(), InputRejection> {
        if self.focused.is_none() {
            return Err(InputRejection::NoFocus);
        }
        if matches!(event, InputEvent::Text(c) if c.is_control()) {
            return Err(InputRejection::ControlCharacter);
        }
        self.input.push(event)
    }

    /// Remove the oldest event for the authenticated `owner` and `handle`.
    ///
    /// Returns `Ok(None)` for a live owned but unfocused or idle window, or
    /// an error for a stale handle or wrong owner. Unsuccessful polls cannot
    /// consume another window's input. Focus or resize drops older events.
    pub fn poll_input(&mut self, owner: Owner, handle: Handle) -> Result<Option<InputEvent>, Error> {
        self.owned(owner, handle)?;
        if self.focused != Some(handle) {
            return Ok(None);
        }
        Ok(self.input.pop())
    }

    /// Return current dock-projection counts and focus for the supplied key.
    pub fn group(&self, app: AppKey) -> Group {
        let count = self.slots.iter().flatten().filter(|w| w.app == app).count();
        let focused = self.focused.and_then(|h| self.get(h))
            .filter(|w| w.app == app).map(|w| w.handle);
        Group { count, focused }
    }

    /// Return only a live owned record, distinguishing stale and foreign input.
    fn owned(&self, owner: Owner, handle: Handle) -> Result<Window, Error> {
        let window = self.get(handle).ok_or(Error::StaleHandle)?;
        if window.owner != owner {
            return Err(Error::WrongOwner);
        }
        Ok(window)
    }

    /// Rotate the focus epoch without wrapping. Leave focus unchanged on error.
    fn bump_focus(&mut self) -> Result<(), Error> {
        self.focus_epoch = self.focus_epoch.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(())
    }
}
