//! Bounded per-tab undo. Keep replaced ranges only, never entire document
//! snapshots on each keystroke. Revision IDs distinguish branches after undo.

use super::Document;
use alloc::{collections::VecDeque, string::String, vec::Vec};

type Position = (usize, usize);
pub(super) const MAX_BYTES: usize = 256 * 1024;
const MAX_EDITS: usize = 128;

struct Change {
    start: Position,
    old_end: Position,
    new_end: Position,
    before: String,
    after: String,
    from: u64,
    to: u64,
}

impl Change {
    fn bytes(&self) -> usize {
        self.before.len() + self.after.len()
    }
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    bytes: usize,
    next: u64,
    revision: u64,
    saved: u64,
}

impl History {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub(super) fn mark_saved(&mut self) {
        self.saved = self.revision;
    }

    fn record(
        &mut self,
        start: Position,
        old_end: Position,
        new_end: Position,
        before: Option<String>,
        after: String,
    ) {
        let from = self.revision;
        self.next += 1;
        self.revision = self.next;
        for item in self.redo.drain(..) {
            self.bytes -= item.bytes();
        }
        let Some(before) = before else {
            // Edits bigger than the budget are valid, but old positions
            // cannot be replayed across an unrecorded replacement.
            self.undo.clear();
            self.bytes = 0;
            return;
        };
        let item = Change {
            start,
            old_end,
            new_end,
            before,
            after,
            from,
            to: self.revision,
        };
        self.bytes += item.bytes();
        self.undo.push_back(item);
        while self.undo.len() > MAX_EDITS || self.bytes > MAX_BYTES {
            self.bytes -= self.undo.pop_front().unwrap().bytes();
        }
    }
}

impl Document {
    pub(super) fn replace(&mut self, text: String) {
        let (start, end) = self.selection().unwrap_or((self.cur, self.cur));
        let before = MAX_BYTES
            .checked_sub(text.len())
            .and_then(|n| self.selected_text(n).ok());
        self.apply(&text);
        self.history.record(start, end, self.cur, before, text);
        self.dirty = true;
    }

    pub(super) fn undo(&mut self) {
        let Some(edit) = self.history.undo.pop_back() else {
            return;
        };
        self.anchor = Some(edit.start);
        self.cur = edit.new_end;
        self.apply(&edit.before);
        self.history.revision = edit.from;
        self.dirty = self.history.revision != self.history.saved;
        self.history.redo.push(edit);
    }

    pub(super) fn redo(&mut self) {
        let Some(edit) = self.history.redo.pop() else {
            return;
        };
        self.anchor = Some(edit.start);
        self.cur = edit.old_end;
        self.apply(&edit.after);
        self.history.revision = edit.to;
        self.dirty = self.history.revision != self.history.saved;
        self.history.undo.push_back(edit);
    }
}
