//! Outcomes of parked, long poll calls after a read of the private archive.
//! Only the leader of the original process contributes. No extra poll, clock
//! read or access to the application's descriptor array is needed.
use core::fmt;

const CALLS: usize = 6;

#[derive(Default)]
pub(in crate::runtime) struct Resumed {
    armed: bool,
    counts: [u32; 4],
    used: u8,
    calls: [u16; CALLS],
    errors: [u8; CALLS],
}

impl Resumed {
    pub(in crate::runtime) fn arm(&mut self, eligible: bool) {
        self.armed = eligible;
    }

    pub(in crate::runtime) fn complete(&mut self, result: Result<u64, i32>) {
        if !core::mem::take(&mut self.armed) {
            return;
        }
        let index = match result {
            Ok(0) => 1,
            Ok(_) => 0,
            Err(4) => 2,
            Err(_) => 3,
        };
        self.counts[index] = self.counts[index].saturating_add(1);
    }

    // Freeze the first few dispatches following the first actual timeout.
    // Calls handled locally without a dispatch do not enter this record.
    pub(in crate::runtime) fn after(&mut self, number: u64, error: Option<i32>) {
        let at = self.used as usize;
        if self.counts[1] == 0 || at == CALLS {
            return;
        }
        self.calls[at] = number.min(512) as u16;
        self.errors[at] = match error {
            None => 0,
            Some(e @ 1..=133) => e as u8,
            Some(_) => 255,
        };
        self.used += 1;
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.counts != [0; 4] {
            let [ready, timeout, interrupted, failed] = self.counts;
            write!(f, " resume={ready}/{timeout}/{interrupted}/{failed}")?;
            for i in 0..self.used as usize {
                write!(f, "/{}/{}", self.calls[i], self.errors[i])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Resumed;
    use crate::{context::Registers, runtime::Machine, store::Store};
    use alloc::string::ToString;

    #[test]
    fn an_actual_parked_poll_reports_readiness_once_and_ignores_other_groups() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut regs = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let event = m.event_syscall(290, [0; 6]).unwrap();
        m.vm.put(p, event | (1 << 32)).unwrap();
        m.vm.put(p + 96, 10).unwrap();
        assert_eq!(m.event_syscall(271, [p, 1, p + 96, 0, 0, 0]), Ok(0));
        // There is no private archive in this fixture. Enable just the
        // observation after checking that it would normally be disabled.
        assert!(!m.events.3.armed);
        m.events.3.arm(true);
        m.rotate(&mut regs, false).unwrap();
        assert!(m.scheduler_parked);
        m.poll_runnable(&mut regs).unwrap();
        assert_eq!(m.events.3.counts, [0; 4]);
        assert_eq!(m.events.write(event as i32, &1u64.to_le_bytes(), 1), Ok(8));
        m.poll_runnable(&mut regs).unwrap();
        assert_eq!(regs.rax, 1);
        assert_eq!(m.events.3.counts, [1, 0, 0, 0]);
        assert_eq!(m.events.clone().3.counts, [0; 4]);
        m.events.3.complete(Ok(0));
        m.record_call(257, Some(2));
        assert!(m.startup_activity().to_string().contains(" resume=1/0/0/0"));
        m.events.3.arm(true);
        m.events.3.complete(Ok(0));
        m.record_call(257, Some(2));
        let child = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = child;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), child);
        m.record_call(12, Some(22));
        assert!(
            m.startup_activity()
                .to_string()
                .contains(" resume=1/1/0/0/257/2")
        );
        assert!(!m.startup_activity().to_string().contains("/257/2/12/"));
    }

    #[test]
    fn interrupted_failed_and_short_polls_do_not_open_or_rewrite_the_prefix() {
        assert!(core::mem::size_of::<Resumed>() <= 40);
        let mut monitor = Resumed::default();
        for answer in [Err(4), Err(14), Ok(2)] {
            monitor.arm(true);
            monitor.complete(answer);
            monitor.after(123, Some(5));
        }
        monitor.arm(false);
        monitor.complete(Ok(0));
        assert_eq!(monitor.counts, [1, 0, 1, 1]);
        assert_eq!(monitor.used, 0);
        monitor.arm(true);
        monitor.complete(Ok(0));
        monitor.after(u64::MAX, Some(-1234567));
        for i in 0..100 {
            monitor.after(i, None);
        }
        assert_eq!(monitor.used, 6);
        assert_eq!(monitor.calls, [512, 0, 1, 2, 3, 4]);
        assert_eq!(monitor.errors, [255, 0, 0, 0, 0, 0]);
    }
}
