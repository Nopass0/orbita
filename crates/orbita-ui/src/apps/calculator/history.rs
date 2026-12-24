//! Session-local calculator history and reversible navigation.

use alloc::{
    collections::VecDeque,
    string::{String, ToString},
};
use orbita_calc::editor::Editor;

pub(super) const LIMIT: usize = 16;

/// A bounded queue of successful calculations, with a separate unsaved draft.
#[derive(Default)]
pub(super) struct History {
    entries: VecDeque<Editor>,
    answers: VecDeque<String>,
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
            self.answers.pop_front();
        }
        self.entries.push_back(entry.clone());
        self.answers.push_back(match entry.value() {
            Some(Ok(n)) => n.to_string(),
            _ => String::new(),
        });
    }

    pub(super) fn entry(&self, position: usize) -> Option<(&Editor, &str)> {
        let index = self.entries.len().checked_sub(1)?.checked_sub(position)?;
        Some((self.entries.get(index)?, self.answers.get(index)?))
    }

    pub(super) fn select(&mut self, position: usize, current: &Editor) -> Option<Editor> {
        let index = self.entries.len().checked_sub(1)?.checked_sub(position)?;
        if self.selected.is_none() {
            self.draft = Some(current.clone());
        }
        self.selected = Some(index);
        self.entries.get(index).cloned()
    }

    /// Returns the number of stored calculations, at most [`LIMIT`].
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether an older entry is available for recall.
    pub(super) fn has_older(&self) -> bool {
        self.selected
            .map_or(!self.entries.is_empty(), |index| index > 0)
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

    /// Returns the maximum number of stored calculations (16).
    #[cfg(test)]
    pub(super) const fn capacity(&self) -> usize {
        LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Creates a successful fixed-size editor for the given `expression: &str`.
    fn calculation(expression: &str) -> Editor {
        let mut editor = Editor::new();
        editor.append(expression).unwrap();
        editor.submit().unwrap();
        editor
    }

    #[test]
    fn queue_is_bounded_and_consecutive_duplicates_share_a_slot() {
        let mut history = History::default();
        for value in 0..24 {
            history.record(&calculation(&alloc::format!("{value}")));
        }
        history.record(&calculation("23"));
        assert_eq!(history.entries.len(), LIMIT);
        assert_eq!(history.entries.front().unwrap().expression(), "8");
        assert_eq!(history.entries.back().unwrap().expression(), "23");
    }

    #[test]
    fn backward_and_forward_navigation_restore_the_original_draft() {
        let mut history = History::default();
        let mut draft = Editor::new();
        draft.append("9+").unwrap();
        assert!(!history.has_older());
        assert!(history.older(&draft).is_none());
        history.record(&calculation("2*3"));
        history.record(&calculation("7-4"));
        assert_eq!(history.older(&draft).unwrap().result(), Some(Ok(3)));
        assert_eq!(history.older(&draft).unwrap().result(), Some(Ok(6)));
        assert!(!history.has_older());
        assert!(history.older(&draft).is_none());
        assert!(history.has_newer());
        assert_eq!(history.newer().unwrap().expression(), "7-4");
        let restored = history.newer().unwrap();
        assert_eq!(restored.expression(), "9+");
        assert_eq!(restored.result(), None);
        assert!(!history.has_newer());
    }
}
