//! Classify only a saved wait record, without looking at any object it
//! refers to. In particular, do not collect an event or consume an edge.
use super::{Block, Tasks};
use crate::{prelude::*, runtime::events};
use core::fmt::Write;

#[derive(Debug, Clone, Copy)]
enum State {
    Ready,
    Futex,
    Poll,
    Epoll,
    Read,
    Write,
    Child,
    Signal,
    Sleep,
    Other,
    Gone,
}

fn classify(wait: Option<Block>) -> (State, bool) {
    match wait {
        None => (State::Ready, false),
        Some(Block::Futex { timeout, .. } | Block::Pi { timeout, .. }) => {
            (State::Futex, timeout.is_some())
        }
        Some(Block::Events(w)) => {
            let state = if w.ep == -1 { State::Poll } else { State::Epoll };
            (state, w.deadline.is_some())
        }
        Some(Block::LocalIo { mask, .. }) if mask & events::IN != 0 => (State::Read, false),
        Some(Block::LocalIo { .. }) => (State::Write, false),
        Some(Block::Child(_)) => (State::Child, false),
        Some(Block::Signal { deadline, .. }) => (State::Signal, deadline.is_some()),
        Some(Block::Sleep(_)) => (State::Sleep, true),
        Some(Block::Audio { .. }) => (State::Other, true),
        Some(Block::FileLock { .. }) => (State::Other, false),
    }
}

impl Tasks {
    fn waits(&self, leader: u64, current: Option<u64>) -> (State, bool, [usize; 10], usize) {
        // During a parked selection even the last current TID is queued.
        // It must not be counted twice or reported as runnable.
        let rows = self.pending.iter().map(|task| (task.tid, task.wait));
        let mut counts = [0usize; State::Gone as usize];
        let mut main = State::Gone;
        let mut timed = 0;
        let mut main_timed = false;
        for (tid, wait) in rows.chain(current.map(|tid| (tid, self.wait))) {
            let (state, deadline) = classify(wait);
            counts[state as usize] += 1;
            timed += usize::from(deadline);
            if tid == leader {
                main = state;
                main_timed = deadline;
            }
        }
        (main, main_timed, counts, timed)
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    pub(in crate::runtime) fn startup_waits(&self, leader: u64, current: Option<u64>) -> [usize; 13] {
        let (state, deadline, counts, timed) = self.waits(leader, current);
        let mut row = [0; 13];
        row[0] = state as usize;
        row[1] = usize::from(deadline);
        row[2..12].copy_from_slice(&counts);
        row[12] = timed;
        row
    }

    pub(in crate::runtime) fn append_waits(&self, text: &mut String, leader: u64, current: Option<u64>) {
        let (main, main_timed, counts, timed) = self.waits(leader, current);
        let [ready, futex, poll, epoll, read, write, child, signal, sleep, other] = counts;
        let _ = write!(text,
            " main={main:?} deadline={} ready={ready} futex={futex} poll={poll} epoll={epoll} read={read} write={write} child={child} signal={signal} sleep={sleep} other={other} timed={timed}",
            u8::from(main_timed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_write_and_poll_omit_private_numbers_and_invalid_table_addresses() {
        let mut tasks = Tasks::default();
        let poll = events::Waiting { ep: -1, address: u64::MAX, count: 77, deadline: None };
        for (wait, state) in [
            (Block::Events(poll), "Poll"),
            (Block::LocalIo { fd: 4321, endpoint: 8765, mask: events::IN }, "Read"),
            (Block::LocalIo { fd: 6543, endpoint: 6789, mask: events::OUT }, "Write"),
        ] {
            tasks.wait = Some(wait);
            let mut text = String::new();
            tasks.append_waits(&mut text, 1, Some(1));
            assert!(text.starts_with(&format!(" main={state} deadline=0 ready=0 ")));
            assert!(!text.contains("77") && !text.contains("43") && !text.contains("67"));
            assert!(text.ends_with("timed=0"));
        }
    }
}
