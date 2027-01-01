//! A Linux anonymous pipe has a bounded number of page slots. Reading
//! part of the first page does not free a slot. A short write can still
//! fit at the tail of the last page even without a writable poll event.
//! Keep only the page lengths in addition to the actual queued bytes.
use super::{PIPE_SIZE, Result};
use alloc::collections::VecDeque;

const PAGE: usize = 4096;
const SLOTS: usize = PIPE_SIZE / PAGE;

#[derive(Default)]
pub(super) struct Pipe {
    bytes: VecDeque<u8>,
    used: [u16; SLOTS],
    first: u8,
    slots: u8,
    consumed: u16,
    reader_epoch: u64,
    space: u64,
}

impl Pipe {
    pub(super) fn generation(&self) -> (u64, u64) {
        (self.reader_epoch, self.space)
    }

    pub(super) fn writable(&self) -> bool {
        usize::from(self.slots) < SLOTS
    }

    pub(super) fn unread(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn readable(&self) -> bool {
        !self.bytes.is_empty()
    }

    pub(super) fn write(&mut self, data: &[u8]) -> Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let next = usize::from(self.first) + usize::from(self.slots);
        let tail = (next + SLOTS - 1) % SLOTS;
        // Only the sub-page part may merge, and only as a whole. Writes
        // up to PIPE_BUF must never return a partial count for lack of space.
        let remainder = data.len() % PAGE;
        let merge = if self.slots != 0 && usize::from(self.used[tail]) + remainder <= PAGE {
            remainder
        } else {
            0
        };
        let extra = (data.len() - merge).min((SLOTS - usize::from(self.slots)) * PAGE);
        let take = merge + extra;
        self.bytes.try_reserve(take).map_err(|_| 12)?;
        // A nonempty pipe write also notifies readers on EAGAIN. Existing
        // bytes stay readable and an edge watcher gets a fresh notification.
        self.reader_epoch = self.reader_epoch.wrapping_add(1);
        if take == 0 {
            return Err(11);
        }
        self.bytes.extend(&data[..take]);
        self.used[tail] += merge as u16;
        for i in 0..extra.div_ceil(PAGE) {
            self.used[(next + i) % SLOTS] = (extra - i * PAGE).min(PAGE) as u16;
            self.slots += 1;
        }
        Ok(take)
    }

    pub(super) fn read(
        &mut self,
        n: usize,
        copy: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<usize> {
        let take = n.min(self.bytes.len());
        let (head, _) = self.bytes.as_slices();
        if head.len() >= take {
            copy(&head[..take])?;
        } else {
            copy(&self.bytes.make_contiguous()[..take])?;
        }
        // No data, capacity or wakeup is committed before successful copyout.
        let full = !self.writable();
        self.bytes.drain(..take);
        let mut left = take;
        while left != 0 {
            let available = usize::from(self.used[usize::from(self.first)] - self.consumed);
            if left < available {
                self.consumed += left as u16;
                break;
            }
            left -= available;
            self.consumed = 0;
            self.first = ((usize::from(self.first) + 1) % SLOTS) as u8;
            self.slots -= 1;
        }
        if full && self.writable() {
            self.space = self.space.wrapping_add(1);
        }
        Ok(take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_full_slot_ring_accepts_only_whole_short_writes_in_the_remaining_tail() {
        let mut pipe = Pipe::default();
        let data = vec![3; PIPE_SIZE - 2];
        assert_eq!(pipe.write(&data), Ok(data.len()));
        assert!(!pipe.writable());
        assert_eq!(pipe.write(b"abc"), Err(11));
        assert_eq!(pipe.write(b"de"), Ok(2));
        let epoch = pipe.generation();
        assert_eq!(pipe.read(PAGE, |_| Err(14)), Err(14));
        assert_eq!(pipe.generation(), epoch);
        assert!(!pipe.writable());
        let n = pipe.read(PIPE_SIZE, |payload| {
            assert_eq!(&payload[..data.len()], data);
            assert_eq!(&payload[data.len()..], b"de");
            Ok(())
        });
        assert_eq!(n, Ok(PIPE_SIZE));
        assert!(pipe.writable() && !pipe.readable());
    }

    #[test]
    fn consumed_prefix_cannot_be_reused_as_tail_space_and_page_slots_wrap() {
        let mut pipe = Pipe::default();
        for i in 0..(SLOTS * 3) {
            let byte = i as u8;
            assert_eq!(pipe.write(&[byte; PAGE]), Ok(PAGE));
            assert_eq!(pipe.read(PAGE - 1, |_| Ok(())), Ok(PAGE - 1));
            assert_eq!(pipe.write(&[42]), Ok(1));
            assert_eq!(pipe.slots, 2);
            assert_eq!(
                pipe.read(2, |slice| {
                    assert_eq!(slice, &[byte, 42]);
                    Ok(())
                }),
                Ok(2)
            );
            assert!(!pipe.readable());
        }
    }
}
