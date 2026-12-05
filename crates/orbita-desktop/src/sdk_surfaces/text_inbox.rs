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

    /// Copy a complete UTF-8 prefix into `scratch` and deliver it once.
    ///
    /// Commit the consumed scalars only after the trusted receiver succeeds.
    /// Neither a short buffer nor a failed delivery removes queued input.
    pub(super) fn try_deliver_utf8<E>(
        &mut self, scratch: &mut [u8], deliver: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<usize, E> {
        let mut bytes = 0;
        let mut scalars = 0;
        for offset in 0..self.count {
            let index = (self.head + offset) % MAX_FOCUSED_TEXT_EVENTS;
            let Some(scalar) = self.slots[index] else { break };
            let width = scalar.len_utf8();
            if width > scratch.len() - bytes {
                break;
            }
            scalar.encode_utf8(&mut scratch[bytes..bytes + width]);
            bytes += width;
            scalars += 1;
        }
        if scalars == 0 {
            return Ok(0);
        }
        deliver(&scratch[..bytes])?;
        for _ in 0..scalars {
            let _ = self.pop();
        }
        Ok(bytes)
    }

    /// Forget pending text and reset the indexes for a different focus lifetime.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}
