//! Fixed categories attached only to an abnormal browser-worker exit.
//! No process addresses, JavaScript, register contents or request parameters
//! are retained. Memory errors are observations, not an attribution of cause.
use super::Action;
use core::fmt;

#[derive(Default)]
pub(super) struct Trace {
    stage: u8,
    fault: [u8; 4],
    vm: u8,
}

impl Trace {
    pub(super) fn begin(&mut self) {
        self.stage = 1; // root or entry precondition
        self.fault = [0; 4];
    }

    pub(super) fn prepare(&mut self, resumed: bool) {
        self.stage = if resumed { 3 } else { 2 };
    }

    pub(super) fn entering(&mut self) {
        self.stage = 4; // process slot or role
    }

    pub(super) fn returned(&mut self, sentinel: bool, fault: [u8; 4], events: Option<u8>) {
        self.fault = fault;
        self.vm = events.unwrap_or(0);
        self.stage = if fault[0] != 0 {
            7 // hardware exception captured for this root
        } else if sentinel {
            6 // fault sentinel without an observed exception
        } else {
            5 // reported status, including a rejected syscall return
        };
    }
}

impl fmt::Display for Trace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [kind, access, target, stack] = self.fault;
        write!(
            f,
            "{} {kind} {access} {target} {stack} {}",
            self.stage, self.vm
        )
    }
}

// Accumulate distinct events over the worker lifetime. A successful fallback
// does not remove an earlier denial and no result is altered.
pub(crate) fn memory_event(number: u64, first: u64, action: Action) -> u8 {
    match (number, action) {
        (9, Action::Resume(n)) if n == -12i64 as u64 => 1,
        (10, Action::Resume(n)) if n == -12i64 as u64 => 2,
        (9 | 10, Action::Resume(n)) if n == -13i64 as u64 => 4,
        (12, Action::Resume(n)) if first != 0 && n != first => 8,
        (_, Action::Exit(139)) => 16,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_and_protection_failures_stay_separate() {
        let denied = Action::Resume(-13i64 as u64);
        let no_memory = Action::Resume(-12i64 as u64);
        assert_eq!(memory_event(9, 0, no_memory), 1);
        assert_eq!(memory_event(10, 0, no_memory), 2);
        assert_eq!(memory_event(10, 0, denied), 4);
        assert_eq!(memory_event(9, 0, denied), 4);
        assert_eq!(memory_event(11, 0, no_memory), 0);
        assert_eq!(memory_event(12, 0, Action::Resume(4096)), 0);
        assert_eq!(memory_event(12, 1, Action::Resume(4096)), 8);
        assert_eq!(memory_event(12, 4096, Action::Resume(4096)), 0);
        assert_eq!(memory_event(9, 0, Action::Exit(139)), 16);
    }

    #[test]
    fn a_new_entry_never_reuses_a_cpu_fault() {
        let mut report = Trace::default();
        report.begin();
        assert_eq!(report.stage, 1);
        report.prepare(false);
        assert_eq!(report.stage, 2);
        report.prepare(true);
        assert_eq!(report.stage, 3);
        report.entering();
        assert_eq!(report.stage, 4);
        report.returned(true, [4, 2, 2, 3], Some(1));
        assert_eq!(report.stage, 7);
        report.begin();
        assert_eq!(report.fault, [0; 4]);
        assert_eq!(report.vm, 1);
        report.returned(true, [0; 4], Some(1));
        assert_eq!(report.stage, 6);
        report.returned(false, [0; 4], Some(1));
        assert_eq!(report.stage, 5);
    }
}
