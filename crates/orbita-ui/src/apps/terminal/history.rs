//! Per-window command history, with reversible navigation through a draft.

use alloc::{collections::VecDeque, string::String};
use crate::ui::TextEdit;

#[cfg(test)]
use orbita_sdk::view::workspace::history::{MAX_COMMANDS, MAX_COMMAND_BYTES};

/// Holds recent commands and the exact draft displaced by history navigation.
#[derive(Default)]
pub(super) struct History {
    recent: VecDeque<String>,
    position: Option<usize>,
    draft: Option<TextEdit>,
}

impl History {
    /// Records nonempty `command: &str` if within the history size limit.
    /// Discards adjacent duplicates and evicts the oldest entry at capacity.
    /// Returns `()` and ends any active navigation even if not recorded.
    pub(super) fn submit(&mut self, command: &str) {
        self.cancel();
        orbita_sdk::view::workspace::history::record(&mut self.recent, command);
    }

    pub(super) fn listing(&self, args: &str) -> String {
        orbita_sdk::view::workspace::history::listing(&self.recent, args)
    }

    /// A suggestion is only the suffix of a previously submitted literal. It
    /// is never sent to the interpreter until the user submits the prompt.
    pub(super) fn suggestion(&self, edit: &TextEdit) -> Option<&str> {
        if self.position.is_some() || edit.text.is_empty() || edit.cursor != edit.anchor
            || edit.text.len() >= orbita_sdk::view::workspace::history::MAX_COMMAND_BYTES
            || edit.cursor != edit.text.chars().count() { return None; }
        self.recent.iter().rev().find_map(|s| {
            s.strip_prefix(edit.text.as_str()).filter(|suffix| !suffix.is_empty())
        })
    }

    /// Moves to an older command, preserving `entry: &mut TextEdit` as the
    /// draft at the start of navigation. Returns `()`; the oldest is stable.
    pub(super) fn older(&mut self, entry: &mut TextEdit) {
        let position = match self.position {
            Some(position) => position.checked_sub(1),
            None => self.recent.len().checked_sub(1),
        };
        let Some(position) = position else { return };
        if self.position.is_none() {
            self.draft = Some(core::mem::take(entry));
        }
        entry.set(&self.recent[position]);
        self.position = Some(position);
    }

    /// Moves toward the newest command or restores the exact saved draft,
    /// including selection, in `entry: &mut TextEdit`. Returns `()`.
    pub(super) fn newer(&mut self, entry: &mut TextEdit) {
        let Some(position) = self.position else { return };
        if let Some(command) = self.recent.get(position + 1) {
            self.position = Some(position + 1);
            entry.set(command);
        } else {
            self.position = None;
            if let Some(draft) = self.draft.take() {
                *entry = draft;
            }
        }
    }

    /// Returns the most recent index containing the exact `query`, optionally
    /// exclusive of `before`. An empty query does not recall a command.
    pub(super) fn rfind(&self, query: &str, before: Option<usize>) -> Option<usize> {
        if query.is_empty() {
            return None;
        }
        (0..before.unwrap_or(self.recent.len()).min(self.recent.len())).rev()
            .find(|&i| self.recent[i].contains(query))
    }

    /// Borrows the command at `index`, or returns `None` if out of bounds.
    pub(super) fn get(&self, index: usize) -> Option<&str> {
        self.recent.get(index).map(String::as_str)
    }

    /// Returns `()` after dropping the draft and resetting navigation.
    /// Stored commands remain available.
    pub(super) fn cancel(&mut self) {
        self.position = None;
        self.draft = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_unicode_draft_cursor_and_selection_without_editing_history() {
        let mut history = History::default();
        history.submit("echo before");
        history.submit("pwd");
        let original = TextEdit { text: "эхо черновик".into(), cursor: 3, anchor: 1 };
        let mut entry = original.clone();
        history.older(&mut entry);
        assert_eq!(entry.text, "pwd");
        entry.set("pwd edited");
        history.older(&mut entry);
        assert_eq!(entry.text, "echo before");
        history.older(&mut entry);
        assert_eq!(entry.text, "echo before");
        history.newer(&mut entry);
        assert_eq!(entry.text, "pwd");
        history.newer(&mut entry);
        assert_eq!(entry, original);
        history.newer(&mut entry);
        assert_eq!(entry, original);
    }

    #[test]
    fn retains_a_bounded_window_without_empty_duplicate_or_large_commands() {
        let mut history = History::default();
        for i in 0..(MAX_COMMANDS + 4) {
            history.submit(&alloc::format!("echo {i}"));
        }
        let last = alloc::format!("echo {}", MAX_COMMANDS + 3);
        history.submit(&last);
        history.submit("");
        history.submit(&"x".repeat(MAX_COMMAND_BYTES + 1));
        assert_eq!(history.recent.len(), MAX_COMMANDS);
        assert_eq!(history.recent.front().unwrap(), "echo 4");
        assert_eq!(history.recent.back().unwrap(), &last);
    }
}
