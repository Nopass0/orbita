//! Bounded desktop state for a set of verified layout descriptors.
//!
//! Boot snapshots use verified installed descriptors. Explicit commands load
//! separate user files for this session, without persisting their selection.

mod user_files;

use alloc::vec::Vec;
use orbita_abi::keyboard_layout::{
    installed::{InstalledIndex, InstalledIndexError, InstalledPackPath, MAX_LAYOUTS},
    Layout, LayoutError, MAX_BYTES,
};

use super::session_layout::SessionLayout;

/// Failure to replace or select the custom portion of the layout menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionLayoutsError {
    /// Reserved built-in ID cannot be presented as a custom layout.
    Reserved,
    /// The replacement contains a duplicate stable ID.
    Duplicate,
    /// The set is larger than the installed index limit.
    Full,
    /// The selected stable ID does not appear in the set.
    Unknown,
    /// Could not reserve space for the bounded list.
    Allocation,
}

/// Why restoring an on-disk layout snapshot did not replace the old one.
#[derive(Debug, Eq, PartialEq)]
pub enum RestoreLayoutsError<E> {
    /// The entire bounded index must be valid before any pack is loaded.
    Index(InstalledIndexError),
    /// The bounded reader could not read the indexed pack.
    Read(usize, E),
    /// A pack exceeded its byte limit or could not be parsed.
    Format(usize, LayoutError),
    /// The pack identifies itself as a different layout.
    Identity(usize),
    /// The verified snapshot could not be represented as session state.
    State(SessionLayoutsError),
}

/// Custom choices in install order with at most one active choice.
///
/// Built-in EN/RU remains a separate setting and is used when no custom
/// entry is active. The menu can borrow this list without copying it.
#[derive(Default)]
pub struct SessionLayouts {
    entries: Vec<SessionLayout>,
    selected: Option<usize>,
    // Session files are appended after the verified boot snapshot.
    first_user: Option<usize>,
}

impl SessionLayouts {
    /// Move one previously verified boot candidate into an inactive list.
    /// This retains the single-candidate diagnostic path without changing input.
    pub fn from_candidate(mut entry: SessionLayout) -> Self {
        entry.set_selected(false);
        Self { entries: alloc::vec![entry], selected: None, first_user: None }
    }

    /// Immediately return to the existing built-in layout without changing it.
    pub fn use_builtin(&mut self) {
        if let Some(old) = self.selected.take() {
            self.entries[old].set_selected(false);
        }
    }

    /// Select a zero-based menu row. A stale or invalid row does not modify state.
    pub fn select_position(&mut self, position: usize) -> Result<(), SessionLayoutsError> {
        if position >= self.entries.len() {
            return Err(SessionLayoutsError::Unknown);
        }
        self.use_builtin();
        self.entries[position].set_selected(true);
        self.selected = Some(position);
        Ok(())
    }

    /// Return the selected zero-based position (for session-only transition reporting).
    pub fn active_position(&self) -> Option<usize> { self.selected }

    /// Replace the entire set of validated layouts atomically.
    ///
    /// `packs` is an iterator of already validated descriptors in menu
    /// order. `requested` is the stable custom ID, or `None` for built-in.
    /// A rejection at any position leaves the previous choices and input
    /// mapping intact. This does not persist either layout or language.
    pub fn replace<'a>(
        &mut self, packs: impl IntoIterator<Item = Layout<'a>>, requested: Option<&str>,
    ) -> Result<(), SessionLayoutsError> {
        let mut next = Self::default();
        for pack in packs {
            next.push(pack)?;
        }
        next.select(requested)?;
        *self = next;
        Ok(())
    }

    /// Restore one complete ordered snapshot using a bounded reader.
    ///
    /// `index_bytes` must contain the entire index, including any trailing
    /// bytes. `read_pack` receives the exact reserved path for each validated
    /// ID and the inclusive byte limit. It must return the entire file or
    /// an error, never a truncated prefix. A bad/missing pack or an invalid
    /// index leaves the old session untouched. No storage is written.
    ///
    /// ```
    /// use orbita_ui::input::session_layouts::SessionLayouts;
    /// let mut layouts = SessionLayouts::default();
    /// layouts.restore(b"OKI\x01\0\0", |_, _| Err::<Vec<u8>, _>("no file")).unwrap();
    /// assert!(layouts.active().is_none());
    /// ```
    pub fn restore<E>(
        &mut self,
        index_bytes: &[u8],
        mut read_pack: impl FnMut(&str, usize) -> Result<Vec<u8>, E>,
    ) -> Result<(), RestoreLayoutsError<E>> {
        let index = InstalledIndex::decode(index_bytes).map_err(RestoreLayoutsError::Index)?;
        let mut next = Self::default();
        for (position, &id) in index.ids().iter().enumerate() {
            let path = InstalledPackPath::for_id(id).map_err(RestoreLayoutsError::Index)?;
            let bytes = read_pack(path.as_str(), MAX_BYTES)
                .map_err(|error| RestoreLayoutsError::Read(position, error))?;
            let pack = Layout::parse(&bytes)
                .map_err(|error| RestoreLayoutsError::Format(position, error))?;
            if pack.id() != id {
                return Err(RestoreLayoutsError::Identity(position));
            }
            next.push(pack).map_err(RestoreLayoutsError::State)?;
        }
        next.select(index.selected()).map_err(RestoreLayoutsError::State)?;
        *self = next;
        Ok(())
    }

    /// Set one custom ID, or clear custom input without changing EN/RU.
    ///
    /// An unknown ID is rejected before deactivating the previous choice.
    pub fn select(&mut self, id: Option<&str>) -> Result<(), SessionLayoutsError> {
        let index = id.map(|id| self.index(id).ok_or(SessionLayoutsError::Unknown)).transpose()?;
        if let Some(new) = index {
            return self.select_position(new);
        }
        self.use_builtin();
        Ok(())
    }

    /// Return choices in the stored menu order.
    pub fn entries(&self) -> &[SessionLayout] { &self.entries }

    /// Return the active custom mapping, if selected.
    pub fn active(&self) -> Option<&SessionLayout> { self.entries.get(self.selected?) }

    fn push(&mut self, pack: Layout<'_>) -> Result<(), SessionLayoutsError> {
        if self.entries.len() == MAX_LAYOUTS {
            return Err(SessionLayoutsError::Full);
        }
        if self.index(pack.id()).is_some() {
            return Err(SessionLayoutsError::Duplicate);
        }
        let layout = SessionLayout::new(pack).ok_or(SessionLayoutsError::Reserved)?;
        self.entries.try_reserve(1).map_err(|_| SessionLayoutsError::Allocation)?;
        self.entries.push(layout);
        Ok(())
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FR: &[u8] = "orbita-keyboard-layout-v1\nfr\nFrançais\n1F\t00E9\t00C9\n".as_bytes();
    const ES: &[u8] = "orbita-keyboard-layout-v1\nes\nEspañol\n1F\t00F1\t00D1\n".as_bytes();
    const EN: &[u8] = b"orbita-keyboard-layout-v1\nen\nEnglish\n1F\t0061\t0041\n";

    fn layout(bytes: &[u8]) -> Layout<'_> { Layout::parse(bytes).unwrap() }

    #[test]
    fn restores_one_choice_in_menu_order_then_switches_without_mutating_builtin() {
        let mut set = SessionLayouts::default();
        set.replace([layout(FR), layout(ES)], Some("es")).unwrap();
        assert_eq!(set.entries()[0].id(), "fr");
        assert_eq!(set.entries()[1].id(), "es");
        assert_eq!(set.active().unwrap().text_for_set1(0x03, false), Some('ñ'));
        set.select(Some("fr")).unwrap();
        assert_eq!(set.active().unwrap().text_for_set1(0x03, true), Some('É'));
        assert_eq!(set.entries().iter().filter(|entry| entry.selected()).count(), 1);
        set.select(None).unwrap();
        assert!(set.active().is_none());
        assert!(set.entries().iter().all(|entry| !entry.selected()));
    }

    #[test]
    fn click_rows_switch_mapping_without_advancing_the_builtin_layout() {
        let mut set = SessionLayouts::default();
        set.replace([layout(FR), layout(ES)], None).unwrap();
        assert_eq!(set.active_position(), None);
        set.select_position(1).unwrap();
        assert_eq!(set.active_position(), Some(1));
        assert_eq!(set.active().unwrap().text_for_set1(0x03, false), Some('ñ'));
        assert_eq!(set.select_position(2), Err(SessionLayoutsError::Unknown));
        assert_eq!(set.active_position(), Some(1));
        set.select_position(0).unwrap();
        assert_eq!(set.active().unwrap().text_for_set1(0x03, true), Some('É'));
        set.use_builtin();
        assert_eq!(set.active_position(), None);
        assert_eq!(set.entries().len(), 2);
    }

    #[test]
    fn restore_reads_exact_paths_in_order_then_enables_only_requested_pack() {
        let mut set = SessionLayouts::default();
        let mut files = [
            ("/etc/orbita-keyboards/fr.orblayout", FR),
            ("/etc/orbita-keyboards/es.orblayout", ES),
        ].into_iter();
        set.restore(b"OKI\x01\x02\x02\x02fr\x02es", |path, limit| {
            let (expected, bytes) = files.next().unwrap();
            assert_eq!((path, limit), (expected, MAX_BYTES));
            Ok::<_, ()>(bytes.to_vec())
        }).unwrap();
        assert!(files.next().is_none());
        assert_eq!(set.active().unwrap().text_for_set1(0x03, false), Some('ñ'));
        assert_eq!(set.entries().iter().filter(|pack| pack.selected()).count(), 1);
    }

    #[test]
    fn invalid_snapshot_never_overwrites_the_previous_choice() {
        let mut set = SessionLayouts::default();
        set.replace([layout(FR)], Some("fr")).unwrap();
        let record = b"OKI\x01\x02\x01\x02es\x02fr";
        let mut oversize = FR.to_vec();
        oversize.resize(MAX_BYTES + 1, b' ');
        assert!(matches!(set.restore(record, |path, _| {
            if path.ends_with("/es.orblayout") { Ok(ES.to_vec()) } else { Err("missing") }
        }), Err(RestoreLayoutsError::Read(1, "missing"))));
        assert!(matches!(set.restore(record, |_, _| Ok::<_, ()>(ES.to_vec())),
            Err(RestoreLayoutsError::Identity(1))));
        assert!(matches!(set.restore(record, |path, _| Ok::<_, ()>(
            if path.ends_with("/es.orblayout") { ES.to_vec() } else { oversize.clone() }
        )), Err(RestoreLayoutsError::Format(1, _))));
        assert!(matches!(set.restore(b"OKI\x01\x01\0\x02ru", |_, _| -> Result<Vec<u8>, ()> {
            panic!("bad index must not load packs")
        }), Err(RestoreLayoutsError::Index(_))));
        assert_eq!(set.entries().len(), 1);
        assert_eq!(set.active().unwrap().text_for_set1(0x03, false), Some('é'));
    }

    #[test]
    fn failed_snapshot_or_choice_leaves_the_active_pack_and_order_unchanged() {
        let mut set = SessionLayouts::default();
        set.replace([layout(FR), layout(ES)], Some("fr")).unwrap();
        assert_eq!(set.replace([layout(ES), layout(EN)], Some("es")), Err(SessionLayoutsError::Reserved));
        assert_eq!(set.replace([layout(ES), layout(ES)], Some("es")), Err(SessionLayoutsError::Duplicate));
        assert_eq!(set.replace([layout(ES)], Some("fr")), Err(SessionLayoutsError::Unknown));
        assert_eq!(set.select(Some("de")), Err(SessionLayoutsError::Unknown));
        assert_eq!(set.entries()[0].id(), "fr");
        assert_eq!(set.active().unwrap().text_for_set1(0x03, false), Some('é'));
    }
}
