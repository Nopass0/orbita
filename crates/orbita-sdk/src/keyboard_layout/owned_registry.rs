//! Small ordered registry for independently owned custom layout packs.

use alloc::vec::Vec;

use super::{MAX_LAYOUTS, OwnedLayout};

/// Why a registry operation was rejected without changing its state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedRegistryError {
    /// This ID is already registered.
    Duplicate,
    /// The ID is reserved for a built-in keyboard layout.
    BuiltIn,
    /// No custom layout has this ID.
    Unknown,
    /// The requested order index is outside the current list.
    Position,
    /// The registry already contains [MAX_LAYOUTS] layouts.
    Full,
    /// Memory could not be reserved for a new entry.
    Allocation,
}

/// Ordered list of at most [MAX_LAYOUTS] custom layouts plus an optional
/// custom selection. It owns the mapped text and metadata, not input files.
/// No method changes system input or persists settings.
#[derive(Default)]
pub struct OwnedRegistry {
    entries: Vec<OwnedLayout>,
    active: Option<usize>,
}

impl OwnedRegistry {
    /// Start with no entries or custom selection.
    pub const fn new() -> Self {
        Self { entries: Vec::new(), active: None }
    }

    /// Store the already validated `layout` at the end without selecting it.
    /// The reserved IDs are `en` and `ru`; a custom ID such as `en-alt` is allowed.
    /// Duplicate, built-in, capacity and allocation errors leave state intact.
    ///
    /// ```ignore
    /// use orbita_sdk::keyboard_layout::{OwnedLayout, OwnedRegistry};
    /// let layout = OwnedLayout::parse(b"orbita-keyboard-layout-v1\nexample\nExample\n1E\t0031\t0021\n").unwrap();
    /// let mut layouts = OwnedRegistry::new();
    /// layouts.register(layout).unwrap();
    /// layouts.select("example").unwrap();
    /// assert_eq!(layouts.active().unwrap().text_for(0x1e, true), Some('!'));
    /// ```
    pub fn register(&mut self, layout: OwnedLayout) -> Result<(), OwnedRegistryError> {
        if matches!(layout.id(), "en" | "ru") {
            return Err(OwnedRegistryError::BuiltIn);
        }
        if self.index(layout.id()).is_some() {
            return Err(OwnedRegistryError::Duplicate);
        }
        if self.entries.len() == MAX_LAYOUTS {
            return Err(OwnedRegistryError::Full);
        }
        self.entries.try_reserve(1).map_err(|_| OwnedRegistryError::Allocation)?;
        self.entries.push(layout);
        Ok(())
    }

    /// Select the exact custom `id`. Unknown IDs leave the previous selection unchanged.
    pub fn select(&mut self, id: &str) -> Result<(), OwnedRegistryError> {
        self.active = Some(self.index(id).ok_or(OwnedRegistryError::Unknown)?);
        Ok(())
    }

    /// Return to the caller's built-in fallback without changing the list.
    pub fn clear_selection(&mut self) { self.active = None; }

    /// Return the active custom layout, if any.
    pub fn active(&self) -> Option<&OwnedLayout> {
        self.entries.get(self.active?)
    }

    /// Iterate read-only over the current order without allocating.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &OwnedLayout> {
        self.entries.iter()
    }

    /// Move `id` to zero-based `position`, preserving all other relative order
    /// and the identity of the selection. Invalid arguments change nothing.
    pub fn move_to(&mut self, id: &str, position: usize) -> Result<(), OwnedRegistryError> {
        let from = self.index(id).ok_or(OwnedRegistryError::Unknown)?;
        if position >= self.entries.len() {
            return Err(OwnedRegistryError::Position);
        }
        if from < position {
            self.entries[from..=position].rotate_left(1);
        } else if from > position {
            self.entries[position..=from].rotate_right(1);
        }
        self.active = self.active.map(|current| match current {
            n if n == from => position,
            n if from < n && n <= position => n - 1,
            n if position <= n && n < from => n + 1,
            n => n,
        });
        Ok(())
    }

    /// Return and remove the entry with `id`. If selected, choose the next
    /// entry in the old order, wrapping to the first, or leave no custom
    /// selection when empty. Removing an unselected entry preserves selection.
    pub fn remove(&mut self, id: &str) -> Result<OwnedLayout, OwnedRegistryError> {
        let index = self.index(id).ok_or(OwnedRegistryError::Unknown)?;
        let removed = self.entries.remove(index);
        self.active = self.active.and_then(|current| match current.cmp(&index) {
            core::cmp::Ordering::Less => Some(current),
            core::cmp::Ordering::Greater => Some(current - 1),
            core::cmp::Ordering::Equal if self.entries.is_empty() => None,
            core::cmp::Ordering::Equal => Some(index % self.entries.len()),
        });
        Ok(removed)
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|layout| layout.id() == id)
    }
}

#[cfg(test)]
mod tests;
