//! Reverse substring search over the bounded per-window terminal history.

use super::History;
use crate::{clipboard::Clipboard, input::{FrameInput, Key}, ui::TextEdit};

const MAX_QUERY_BYTES: usize = 256;

/// Search state is independent of the editable prompt and its selection.
#[derive(Default)]
pub(super) struct HistorySearch {
    query: TextEdit,
    result: Option<usize>,
}

pub(super) enum SearchAction<'a> {
    Stay,
    Cancel,
    Recall(&'a str),
}

/// Matches only Ctrl+R, not an Alt, Super, or Shift shortcut sharing R.
pub(super) fn shortcut(input: &FrameInput) -> bool {
    input.keys.iter().any(|k| k.down && k.key == Key::Char('r') && k.mods.ctrl
        && !k.mods.alt && !k.mods.logo && !k.mods.shift)
}

impl HistorySearch {
    /// Updates the separate query from `input`; consumes Escape or Enter
    /// without ever submitting a shell command. Ctrl+R repeats backwards.
    pub(super) fn update<'a>(&mut self, input: &FrameInput, clipboard: &mut Clipboard,
        history: &'a History, started: bool) -> SearchAction<'a> {
        if input.pressed(Key::Escape) {
            return SearchAction::Cancel;
        }
        if input.keys.is_empty() && input.text.is_empty() {
            return SearchAction::Stay;
        }
        let old = self.query.clone();
        self.query.apply(input, clipboard);
        if self.query.text.len() > MAX_QUERY_BYTES {
            self.query = old;
        } else if self.query.text != old.text {
            self.result = history.rfind(&self.query.text, None);
        } else if !started && shortcut(input) {
            if let Some(previous) = self.result {
                self.result = history.rfind(&self.query.text, Some(previous)).or(Some(previous));
            }
        }
        if input.pressed(Key::Enter) {
            return self.result.and_then(|i| history.get(i))
                .map_or(SearchAction::Stay, SearchAction::Recall);
        }
        SearchAction::Stay
    }

    /// Returns the visible query and its current match, if any.
    pub(super) fn display<'a>(&'a self, history: &'a History) -> (&'a TextEdit, Option<&'a str>) {
        (&self.query, self.result.and_then(|i| history.get(i)))
    }
}
