//! Per-line timing owned by the GUI shell host. No identifier, user data
//! or kernel pointer crosses the boundary to the diagnostic queue.

use core::{cell::Cell, fmt, mem};

#[derive(Default)]
pub(crate) struct TerminalTiming {
    armed: Cell<Option<u64>>,
    completed: Option<u64>,
    first: Option<u64>,
    returned: u64,
    commands: u64,
}

impl TerminalTiming {
    pub(crate) fn arm(&self, begin: u64) {
        self.armed.set(Some(begin));
    }

    pub(crate) fn claim(&mut self) -> Option<u64> {
        self.armed.take()
    }

    pub(crate) fn discard(&mut self) {
        self.armed.set(None);
        self.completed = None;
    }

    pub(crate) fn completed(&mut self, begin: u64) {
        self.completed = Some(begin);
    }

    /// Exactly one completed direct launch must match the shell sample.
    pub(crate) fn finish(&mut self, begin: u64, returned: u64) -> bool {
        self.armed.set(None);
        if self.completed.take() != Some(begin) {
            return false;
        }
        self.first.get_or_insert(begin);
        self.returned = returned;
        self.commands += 1;
        true
    }

    /// One submitted line may contain several commands and redirections.
    /// Report its final shell status only after Terminal consumed the output.
    pub(crate) fn take(&mut self, status: u32, clock: impl FnOnce() -> u64) -> Option<ResultRecord> {
        let line = mem::take(self);
        Some(ResultRecord {
            begin: line.first?,
            ready: clock(),
            status,
            commands: line.commands,
            returned: line.returned,
        })
    }
}

pub(crate) struct ResultRecord {
    begin: u64,
    ready: u64,
    status: u32,
    commands: u64,
    returned: u64,
}

impl fmt::Display for ResultRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "terminal-result: begin_us={} ready_us={} status={} commands={} returned_us={}",
            self.begin, self.ready, self.status, self.commands, self.returned
        )
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::format;

    #[test]
    fn multi_command_status_is_reported_once_after_shell_return() {
        let mut line = TerminalTiming::default();
        for begin in [100, 220] {
            line.arm(begin);
            assert_eq!(line.claim(), Some(begin));
            assert_eq!(line.claim(), None);
            line.completed(begin);
            assert!(line.finish(begin, begin + 50));
            assert!(!line.finish(begin, begin + 51));
        }
        let record = line.take(23, || 311).unwrap();
        assert_eq!(format!("{record}"), "terminal-result: begin_us=100 ready_us=311 status=23 commands=2 returned_us=270");
        assert!(line.take(0, || unreachable!()).is_none());
    }

    #[test]
    fn script_fallback_failed_launch_and_unrelated_host_do_not_inherit_a_sample() {
        let mut line = TerminalTiming::default();
        let mut other = TerminalTiming::default();
        line.arm(1);
        line.discard();
        assert_eq!(line.claim(), None);
        line.arm(2);
        assert!(!line.finish(2, 3));
        assert_eq!(line.claim(), None);
        line.arm(4);
        assert_eq!(line.claim(), Some(4));
        assert!(!line.finish(4, 5));
        line.completed(6);
        assert!(!line.finish(7, 8));
        line.arm(10);
        assert!(line.take(1, || unreachable!()).is_none());
        assert!(line.claim().is_none());
        assert!(!other.finish(10, 11));
        assert!(other.take(0, || unreachable!()).is_none());
    }
}
