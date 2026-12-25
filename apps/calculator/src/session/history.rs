//! Session-local calculator history and reversible navigation.

use alloc::collections::VecDeque;
use orbita_calc::editor::Editor;

pub(super) const LIMIT: usize = 16;

/// A bounded queue of successful calculations, with a separate unsaved draft.
#[derive(Default)]
pub(super) struct History {
    entries: VecDeque<Editor>,
    selected: Option<usize>,
    draft: Option<Editor>,
}

impl History {
    /// Keeps a successful `entry: &Editor`, drops the oldest beyond 16 and
    /// exits navigation. Returns `()`. Consecutive duplicates share one slot.
    pub(super) fn record(&mut self, entry: &Editor) {
        self.detach();
        if self.entries.back().is_some_and(|last| {
            last.mode() == entry.mode() && last.expression() == entry.expression()
        }) {
            return;
        }
        if self.entries.len() == LIMIT {
            self.entries.pop_front();
        }
        self.entries.push_back(entry.clone());
    }

    /// Returns the number of stored calculations, at most [`LIMIT`].
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether an older entry is available for recall.
    pub(super) fn has_older(&self) -> bool {
        self.selected.map_or(!self.entries.is_empty(), |index| index > 0)
    }

    /// Returns whether forward navigation can restore a newer entry or the draft.
    pub(super) fn has_newer(&self) -> bool {
        self.selected.is_some()
    }

    /// Recalls the next older calculation, preserving `current: &Editor`
    /// as a draft on first entry. Returns `None` at the oldest boundary.
    pub(super) fn older(&mut self, current: &Editor) -> Option<Editor> {
        let index = match self.selected {
            Some(index) => index.checked_sub(1)?,
            None => {
                let index = self.entries.len().checked_sub(1)?;
                self.draft = Some(current.clone());
                index
            }
        };
        self.selected = Some(index);
        self.entries.get(index).cloned()
    }

    /// Recalls a newer entry or restores the pre-navigation draft.
    /// Returns `None` outside navigation, leaving the current editor unchanged.
    pub(super) fn newer(&mut self) -> Option<Editor> {
        let next = self.selected? + 1;
        if let Some(entry) = self.entries.get(next) {
            self.selected = Some(next);
            Some(entry.clone())
        } else {
            self.selected = None;
            self.draft.take()
        }
    }

    /// Returns `()` after moving out of history navigation for a new edit.
    /// Stored calculations are not changed; navigation now begins at the newest.
    pub(super) fn detach(&mut self) {
        self.selected = None;
        self.draft = None;
    }
}
