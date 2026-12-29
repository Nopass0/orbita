//! Post-window status of one selected program. The launcher can wait for
//! several children. Keep a count and only the last consumed status, with
//! no PID, pointers or memory contents. Neither peek nor EFAULT is a reap.
use super::{Family, Report, Zombie};
use core::fmt;

#[derive(Default)]
pub(super) struct Receipt {
    exit: u8,
    reaped: u32,
    api: u8,
    copied: bool,
    exec: bool,
    status: i32,
}

impl Family {
    pub(in crate::runtime) fn primary_exit(&mut self, syscall: u8) {
        if self.pid() == 1 {
            self.receipt.exit = syscall;
        }
    }

    pub(super) fn record_wait(&mut self, call: Report, child: Zombie) {
        let (api, copied) = match call {
            Report::Status(address) => (1, address != 0),
            Report::Info { address, keep: false } => (2, address != 0),
            _ => return,
        };
        if self.pid() != 1 {
            self.active.request.consumed(api, copied, child.execed, child.status, child.end);
            return;
        }
        let r = &mut self.receipt;
        r.reaped = r.reaped.saturating_add(1);
        r.api = api;
        r.copied = copied;
        r.exec = child.execed;
        r.status = child.status;
    }

    pub(in crate::runtime) fn wait_outcome(&self) -> impl fmt::Display + '_ {
        &self.receipt
    }
}

impl fmt::Display for Receipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exit_call={} reaped={} api={} copied={} exec={} status={}",
            self.exit, self.reaped, self.api, u8::from(self.copied), u8::from(self.exec), self.status)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Machine, Registers, Store};
    use crate::prelude::*;

    #[test]
    fn wait_and_exit_keep_distinct_real_statuses_and_ignore_peeks_and_faults() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);
        m.family.active.execed = true;
        r.rax = 231;
        assert_eq!(m.syscall(&mut r, [2, 0, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.waitid([1, child, p, 4 | 0x1000000, 0, 0]), Ok(0));
        assert_eq!(m.wait4([child, 1, 0, 0, 0, 0]), Err(14));
        assert_eq!(m.family.wait_outcome().to_string(),
            "exit_call=0 reaped=0 api=0 copied=0 exec=0 status=0");
        assert_eq!(m.wait4([child, p, 0, 0, 0, 0]), Ok(child));
        assert_eq!(m.vm.word(p), Ok(512));
        assert_eq!(m.wait4([child, p, 0, 0, 0, 0]), Err(10));
        r.rax = 60;
        assert_eq!(m.syscall(&mut r, [3, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.exit, Some(3));
        assert_eq!(m.family.wait_outcome().to_string(),
            "exit_call=60 reaped=1 api=1 copied=1 exec=1 status=512");
    }

    #[test]
    fn signalled_child_and_multiple_consumptions_cannot_look_like_one_clean_wait() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for step in 0..2 {
            let id = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
            m.rotate(&mut r, false).unwrap();
            m.terminate_signal(11);
            m.rotate(&mut r, false).unwrap();
            if step == 0 {
                assert_eq!(m.waitid([1, id, p, 4, 0, 0]), Ok(0));
                assert_eq!(m.family.wait_outcome().to_string(),
                    "exit_call=0 reaped=1 api=2 copied=1 exec=0 status=11");
            } else {
                assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Ok(id));
                assert_eq!(m.family.wait_outcome().to_string(),
                    "exit_call=0 reaped=2 api=1 copied=0 exec=0 status=11");
            }
        }
    }
}
