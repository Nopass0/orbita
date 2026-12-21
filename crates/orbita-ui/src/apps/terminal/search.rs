//! Reverse substring search over the bounded per-window terminal history.

use super::History;
use crate::apps::workspace::Endpoint;
use crate::{clipboard::Clipboard, input::{FrameInput, Key}, ui::TextEdit};

const MAX_QUERY_BYTES: usize = 256;

/// Search state is independent of the editable prompt and its selection.
#[derive(Default)]
pub(super) struct HistorySearch {
    query: TextEdit,
    result: Option<usize>,
    hits: u128,
    pending: bool,
    previous: usize,
    recall: bool,
}

pub(super) enum SearchAction<'a> {
    Stay,
    Wait,
    Cancel,
    Recall(&'a str),
}

/// Matches only Ctrl+R, not an Alt, Super, or Shift shortcut sharing R.
pub(super) fn shortcut(input: &FrameInput) -> bool {
    input.keys.iter().any(|k| k.down && k.key == Key::Char('r') && k.mods.ctrl
        && !k.mods.alt && !k.mods.logo && !k.mods.shift)
}

impl HistorySearch {
    fn older(&mut self) {
        if self.hits == 0 { return; }
        let i = 127 - self.hits.leading_zeros() as usize;
        self.hits &= !(1u128 << i);
        self.result = Some(i);
    }

    /// Ignore stale answers and any candidate outside the original local
    /// history. A queued Enter can only put matching text back in the prompt.
    pub(super) fn accept<'a>(&mut self, query: &str, reply: &str, history: &'a History) -> Option<&'a str> {
        if !self.pending || query != self.query.text { return None; }
        self.pending = false;
        let mask = reply.strip_prefix("matches\n").filter(|s| s.len() <= 32)?;
        self.hits = u128::from_str_radix(mask, 16).ok()?;
        for i in 0..128 {
            if self.hits & (1u128 << i) != 0 && !history.get(i).is_some_and(|s| s.contains(query)) {
                self.hits &= !(1u128 << i);
            }
        }
        for _ in 0..=self.previous { self.older(); }
        self.result.filter(|_| self.recall).and_then(|i| history.get(i))
    }

    /// Updates the separate query from `input`; consumes Escape or Enter
    /// without ever submitting a shell command. Ctrl+R repeats backwards.
    pub(super) fn update<'a>(&mut self, input: &FrameInput, clipboard: &mut Clipboard,
        history: &'a History, started: bool, remote: Option<&mut Endpoint>) -> SearchAction<'a> {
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
            if let Some(remote) = remote {
                self.result = None;
                self.hits = 0;
                self.previous = 0;
                self.recall = false;
                self.pending = !self.query.text.is_empty() && remote.latest("reverse\n",
                    alloc::format!("reverse\n{}", self.query.text));
            } else {
                self.result = history.rfind(&self.query.text, None);
            }
        } else if !started && shortcut(input) {
            if self.pending {
                self.previous = (self.previous + 1).min(127);
            } else if remote.is_some() {
                self.older();
            } else if let Some(previous) = self.result {
                self.result = history.rfind(&self.query.text, Some(previous)).or(Some(previous));
            }
        }
        if input.pressed(Key::Enter) {
            if self.pending {
                self.recall = true;
                return SearchAction::Wait;
            }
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
