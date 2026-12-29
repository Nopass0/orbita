//! Diagnostic positions in one private stream. A receipt retains only
//! counters, never the inbox, its endpoint, queued bytes or passed rights.
use super::{Local, Rc, STREAM};
use core::cell::Cell;

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    sent: u64,
    drained: u64,
}

impl Cursor {
    pub(super) fn sent(cursor: &Cell<Self>, n: usize) {
        let old = cursor.get();
        cursor.set(Self { sent: old.sent.saturating_add(n as u64), ..old });
    }

    pub(super) fn drained(cursor: &Cell<Self>, n: usize) {
        let old = cursor.get();
        cursor.set(Self { drained: old.drained.saturating_add(n as u64), ..old });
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
        let cursor = q.delivery.get_or_insert_with(|| Rc::new(Cell::new(Cursor { sent, drained: 0 })));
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
    fn shutdown_discards_packets_without_reporting_a_read_or_keeping_the_peer_alive() {
        let (writer, mut reader) = Local::pair(STREAM).unwrap();
        assert!(writer.receipt(0).is_none());
        let mark = writer.receipt(1).unwrap();
        writer.send(b"x").unwrap();
        reader.shutdown(0).unwrap();
        assert_eq!(reader.recv(&mut [0; 1], false), Ok(0));
        assert!(writer.receipt(1).is_none());
        drop(reader);
        assert!(writer.remote.upgrade().is_none());
        assert_eq!(mark.state(), State::Sent);
        let (writer, _reader) = Local::pair(DGRAM).unwrap();
        assert!(writer.receipt(1).is_none());
    }
}
