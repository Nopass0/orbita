//! Read positions in one private stream. A receipt retains only
//! counters, never the inbox, its endpoint, queued bytes or passed rights.
use super::{Local, Rc, STREAM};
use core::cell::Cell;

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    sent: u64,
    drained: u64,
    #[cfg(feature = "input-profile")]
    watch: Option<(u64, Option<crate::time::Instant>)>,
}

impl Cursor {
    pub(super) fn sent(cursor: &Cell<Self>, n: usize) {
        let old = cursor.get();
        cursor.set(Self { sent: old.sent.saturating_add(n as u64), ..old });
    }

    pub(super) fn drained(cursor: &Cell<Self>, n: usize) {
        let old = cursor.get();
        let next = Self { drained: old.drained.saturating_add(n as u64), ..old };
        // Mark only the first non-peeking removal through the release.
        // Short writes and reads may split this batch arbitrarily.
        #[cfg(feature = "input-profile")]
        let next = match next.watch {
            Some((end, None)) if next.drained >= end => Self {
                watch: Some((end, Some(crate::time::Instant::now()))),
                ..next
            },
            _ => next,
        };
        cursor.set(next);
    }
}

pub(in crate::runtime) struct Receipt {
    cursor: Rc<Cell<Cursor>>,
    through: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::runtime) enum State {
    Queued,
    Sent,
    Drained,
}

impl Receipt {
    #[cfg(feature = "input-profile")]
    pub(in crate::runtime) fn watch_read(&self) -> bool {
        let cursor = self.cursor.get();
        if cursor.watch.is_some() || cursor.drained >= self.through {
            return false;
        }
        self.cursor.set(Cursor { watch: Some((self.through, None)), ..cursor });
        true
    }

    #[cfg(feature = "input-profile")]
    pub(in crate::runtime) fn read_at(&self) -> Option<crate::time::Instant> {
        let (end, at) = self.cursor.get().watch?;
        at.filter(|_| end == self.through)
    }

    // Let a later gesture on the same stream install a watch. A stale
    // receipt can never cancel a different or still unread boundary.
    #[cfg(feature = "input-profile")]
    pub(in crate::runtime) fn finish_read(&self) {
        let cursor = self.cursor.get();
        if let Some((end, Some(_))) = cursor.watch && end == self.through {
            self.cursor.set(Cursor { watch: None, ..cursor });
        }
    }

    // Removal from the queue is not proof of successful guest processing.
    pub(in crate::runtime) fn state(&self) -> State {
        let p = self.cursor.get();
        if p.drained >= self.through {
            State::Drained
        } else if p.sent >= self.through {
            State::Sent
        } else {
            State::Queued
        }
    }
}

impl Local {
    // Wayland has exactly one writer. Its pending output remains in order
    // across short writes. Include the unread prefix already in the inbox.
    pub(in crate::runtime) fn receipt(&self, buffered: usize) -> Option<Receipt> {
        if self.kind != STREAM || self.write_closed || buffered == 0 {
            return None;
        }
        let peer = self.remote.upgrade()?;
        let mut q = peer.try_borrow_mut().ok()?;
        if q.read_closed {
            return None;
        }
        let sent = q.bytes as u64;
        let cursor = q.delivery.get_or_insert_with(|| Rc::new(Cell::new(Cursor {
            sent,
            drained: 0,
            #[cfg(feature = "input-profile")]
            watch: None,
        })));
        Some(Receipt {
            through: cursor.get().sent.checked_add(buffered as u64)?,
            cursor: cursor.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{DGRAM, MAX_QUEUED};
    use crate::prelude::*;

    #[cfg(feature = "input-profile")]
    #[test]
    fn a_single_release_boundary_survives_partial_transfer_and_is_never_retimed() {
        let (writer, reader) = Local::pair(STREAM).unwrap();
        writer.send(b"a").unwrap();
        let press = writer.receipt(1).unwrap();
        let release = writer.receipt(3).unwrap();
        assert!(release.watch_read());
        assert!(!press.watch_read());
        writer.send(b"bc").unwrap();
        assert_eq!(reader.recv(&mut [0; 3], false), Ok(3));
        assert_eq!(press.state(), State::Drained);
        assert!(release.read_at().is_none());
        writer.send(b"de").unwrap();
        assert_eq!(reader.recv(&mut [0; 2], true), Ok(2));
        assert!(release.read_at().is_none());
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        let mark = release.read_at().unwrap();
        assert!(press.read_at().is_none());
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        assert_eq!(release.read_at(), Some(mark));
        assert!(!release.watch_read());
    }

    #[cfg(feature = "input-profile")]
    #[test]
    fn a_stale_or_unread_receipt_cannot_release_the_stream_watch() {
        let (writer, reader) = Local::pair(STREAM).unwrap();
        let first = writer.receipt(1).unwrap();
        let next = writer.receipt(2).unwrap();
        assert!(first.watch_read());
        first.finish_read();
        assert!(!next.watch_read());
        writer.send(b"xy").unwrap();
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        next.finish_read();
        assert!(first.read_at().is_some());
        first.finish_read();
        assert!(next.watch_read());
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        first.finish_read();
        assert!(next.read_at().is_some());
    }

    #[test]
    fn short_writes_peeks_and_other_streams_do_not_complete_a_receipt() {
        let (writer, reader) = Local::pair(STREAM).unwrap();
        let prefix = vec![0; MAX_QUEUED - 1];
        writer.send(&prefix).unwrap();
        let first = writer.receipt(2).unwrap();
        assert_eq!(writer.send(b"xy"), Ok(1));
        assert_eq!(writer.send(b"y"), Err(11));
        let second = writer.receipt(2).unwrap();
        assert_eq!(first.state(), State::Queued);
        assert_eq!(reader.recv(&mut vec![0; MAX_QUEUED], false), Ok(MAX_QUEUED));
        assert_eq!(writer.send(b"yz"), Ok(2));
        assert_eq!(reader.recv(&mut [0; 2], true), Ok(2));
        let (other, peer) = Local::pair(STREAM).unwrap();
        other.send(b"unrelated").unwrap();
        peer.recv(&mut [0; 9], false).unwrap();
        assert_eq!(first.state(), State::Sent);
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        assert_eq!(first.state(), State::Drained);
        assert_eq!(second.state(), State::Sent);
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        assert_eq!(second.state(), State::Drained);
    }

    #[test]
    fn shutdown_keeps_receipts_pending_until_a_real_read() {
        let (writer, mut reader) = Local::pair(STREAM).unwrap();
        let mark = writer.receipt(1).unwrap();
        writer.send(b"x").unwrap();
        reader.shutdown(0).unwrap();
        assert_eq!(reader.recv(&mut [0; 1], true), Ok(1));
        assert_eq!(mark.state(), State::Sent);
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(1));
        assert_eq!(mark.state(), State::Drained);
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(0));
    }

    #[test]
    fn final_close_releases_unread_packets_without_reporting_a_read_or_keeping_the_peer_alive() {
        let (writer, mut reader) = Local::pair(STREAM).unwrap();
        assert!(writer.receipt(0).is_none());
        let mark = writer.receipt(1).unwrap();
        writer.send(b"x").unwrap();
        reader.shutdown(0).unwrap();
        assert_eq!(mark.state(), State::Sent);
        assert!(writer.receipt(1).is_none());
        drop(reader);
        assert!(writer.remote.upgrade().is_none());
        assert_eq!(mark.state(), State::Sent);
        let (writer, _reader) = Local::pair(DGRAM).unwrap();
        assert!(writer.receipt(1).is_none());
    }
}
