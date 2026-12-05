//! Fixed storage for text belonging only to the current compositor focus.

use super::{MAX_FOCUSED_TEXT_EVENTS, TextQueueError};

#[derive(Default)]
pub(super) struct TextInbox {
    slots: [Option<char>; MAX_FOCUSED_TEXT_EVENTS],
    head: usize,
    count: usize,
}

impl TextInbox {
    /// Return the number of additional scalars the queue can accept.
    pub(super) fn remaining(&self) -> usize {
        MAX_FOCUSED_TEXT_EVENTS - self.count
    }

    /// Queue a scalar behind existing items. Full leaves all earlier input intact.
    pub(super) fn push(&mut self, text: char) -> Result<(), TextQueueError> {
        if self.count == MAX_FOCUSED_TEXT_EVENTS {
            return Err(TextQueueError::Full);
        }
        let tail = (self.head + self.count) % MAX_FOCUSED_TEXT_EVENTS;
        self.slots[tail] = Some(text);
        self.count += 1;
        Ok(())
    }

    /// Remove and return the oldest scalar, or leave an empty queue unchanged.
    pub(super) fn pop(&mut self) -> Option<char> {
        if self.count == 0 {
            return None;
        }
        let text = self.slots[self.head].take();
        self.head = (self.head + 1) % MAX_FOCUSED_TEXT_EVENTS;
        self.count -= 1;
        text
    }

    /// Copy complete UTF-8 scalars in queue order into kernel-owned `out`.
    ///
    /// Stop before the first scalar that cannot fit, without consuming it.
    /// Returns the byte count; unused destination bytes are unchanged.
    pub(super) fn drain_utf8(&mut self, out: &mut [u8]) -> usize {
        let mut written = 0;
        while let Some(scalar) = self.slots[self.head] {
            let width = scalar.len_utf8();
            if width > out.len() - written {
                break;
            }
            scalar.encode_utf8(&mut out[written..written + width]);
            let _ = self.pop();
            written += width;
        }
        written
    }

    /// Forget pending text and reset the indexes for a different focus lifetime.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}
