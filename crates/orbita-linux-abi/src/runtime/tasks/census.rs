//! Classify only a saved wait record, without looking at any object it
//! refers to. In particular, do not collect an event or consume an edge.
use super::{Block, Instant, Tasks};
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

fn classify(wait: Option<Block>) -> (State, Option<Instant>) {
    match wait {
        None => (State::Ready, None),
        Some(Block::Futex { timeout, .. } | Block::Pi { timeout, .. }) => {
            (State::Futex, timeout)
        }
        Some(Block::Events(w)) => {
            let state = if w.ep == -1 { State::Poll } else { State::Epoll };
            (state, w.deadline)
        }
        Some(Block::LocalIo { mask, .. }) if mask & events::IN != 0 => (State::Read, None),
        Some(Block::LocalIo { .. }) => (State::Write, None),
        Some(Block::Child(_)) => (State::Child, None),
        Some(Block::Signal { deadline, .. }) => (State::Signal, deadline),
        Some(Block::Sleep(at)) => (State::Sleep, Some(at)),
        Some(Block::Audio { retry, .. }) => (State::Other, Some(retry)),
        Some(Block::FileLock { .. }) => (State::Other, None),
    }
}

impl Tasks {
    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    pub(in crate::runtime) fn other_poll_has(
        &self,
        server: &crate::runtime::unix::Local,
        current: Option<&crate::runtime::signals::Local>,
    ) -> bool {
        let watching = |wait, local: &crate::runtime::signals::Local| {
            matches!(wait, Some(Block::Events(w)) if w.ep == -1)
                && local.display_readers.contains(server)
        };
        current.is_some_and(|task| watching(self.wait, task))
            || self.pending.iter().any(|task| watching(task.wait, &task.local))
    }

    fn waits(
        &self,
        leader: u64,
        current: Option<u64>,
        mut observe: impl FnMut(bool, Instant),
    ) -> (State, bool, [usize; 10], usize) {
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
            if let Some(at) = deadline {
                timed += 1;
                observe(tid == leader, at);
            }
            if tid == leader {
                main = state;
                main_timed = deadline.is_some();
            }
        }
        (main, main_timed, counts, timed)
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    pub(in crate::runtime) fn startup_waits(
        &self,
        leader: u64,
        current: Option<u64>,
        observe: impl FnMut(bool, Instant),
    ) -> ([usize; 13], bool) {
        let (state, deadline, counts, timed) = self.waits(leader, current, observe);
        let mut row = [0; 13];
        row[0] = state as usize;
        row[1] = usize::from(deadline);
        row[2..12].copy_from_slice(&counts);
        row[12] = timed;
        (row, matches!(state, State::Poll))
    }

    pub(in crate::runtime) fn append_waits(&self, text: &mut String, leader: u64, current: Option<u64>) {
        let (main, main_timed, counts, timed) = self.waits(leader, current, |_, _| {});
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
            (Block::LocalIo { fd: 4321, endpoint: events::Endpoint::Shared(8765), mask: events::IN }, "Read"),
            (Block::LocalIo { fd: 6543, endpoint: events::Endpoint::Shared(6789), mask: events::OUT }, "Write"),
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
