//! An in-memory registry of validated data-only layout packs.

use alloc::vec::Vec;

use super::{Layout, LayoutError};

/// Maximum number of custom layouts in one registry.
pub use orbita_abi::keyboard_layout::installed::MAX_LAYOUTS;

/// Why a registry operation did not change the registered or selected layouts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistryError {
    /// The bytes did not define a valid layout.
    Invalid(LayoutError),
    /// That stable ID already exists.
    Duplicate,
    /// No layout is registered under that ID.
    Unknown,
    /// A replacement has a different stable ID.
    Identity,
    /// The registry already holds MAX_LAYOUTS entries.
    Full,
    /// Storage for an otherwise valid layout could not be reserved.
    Allocation,
}

/// At most eight custom layouts, with one optional active selection.
///
/// The owner supplies all layout bytes and decides when to select a layout.
/// This type does not read files, handle key events or change system settings.
/// The registry borrows the pack bytes for its lifetime.
#[derive(Default)]
pub struct Registry<'a> {
    entries: Vec<Layout<'a>>,
    selected: Option<usize>,
}

impl<'a> Registry<'a> {
    /// Start empty, with no active custom layout or allocated table.
    pub const fn new() -> Self {
        Self { entries: Vec::new(), selected: None }
    }

    /// Validate and register a custom layout without selecting it.
    ///
    /// Returns its stable ID, or an error without changing any existing
    /// entry or active selection. Duplicate IDs are not overwritten.
    pub fn register(&mut self, bytes: &'a [u8]) -> Result<&'a str, RegistryError> {
        let layout = Layout::parse(bytes).map_err(RegistryError::Invalid)?;
        let id = layout.id();
        if self.index(id).is_some() {
            return Err(RegistryError::Duplicate);
        }
        if self.entries.len() == MAX_LAYOUTS {
            return Err(RegistryError::Full);
        }
        self.entries.try_reserve(1).map_err(|_| RegistryError::Allocation)?;
        self.entries.push(layout);
        Ok(id)
    }

    /// Replace the contents under an existing ID after validating all bytes.
    ///
    /// A successful replacement keeps the active selection, even if it was
    /// this ID. Invalid data, a mismatched ID or an unknown entry leaves
    /// the registry untouched.
    pub fn replace(&mut self, id: &str, bytes: &'a [u8]) -> Result<(), RegistryError> {
        let index = self.index(id).ok_or(RegistryError::Unknown)?;
        let replacement = Layout::parse(bytes).map_err(RegistryError::Invalid)?;
        if replacement.id() != id {
            return Err(RegistryError::Identity);
        }
        self.entries[index] = replacement;
        Ok(())
    }

    /// Select a previously registered exact stable ID. Unknown IDs do not
    /// change the previous selection.
    pub fn select(&mut self, id: &str) -> Result<(), RegistryError> {
        let index = self.index(id).ok_or(RegistryError::Unknown)?;
        self.selected = Some(index);
        Ok(())
    }

    /// Clear a custom selection. The caller may then use a built-in layout.
    pub fn clear_selection(&mut self) { self.selected = None; }

    /// Read the active custom layout, or None when the owner has not selected one.
    pub fn active(&self) -> Option<&Layout<'a>> {
        self.entries.get(self.selected?)
    }

    /// List registered layouts in insertion order, without allocation.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Layout<'a>> {
        self.entries.iter()
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|layout| layout.id() == id)
    }
}
