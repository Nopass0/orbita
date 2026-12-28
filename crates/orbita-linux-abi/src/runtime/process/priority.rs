//! Linux scheduling queries for the cooperative ELF runtime. Guest
//! threads share a CPU mask, equal quanta and SCHED_OTHER. These
//! queries never inspect the host process or change a native priority.
use super::{Machine, Result};

impl Machine<'_> {
    #[cfg(not(feature = "tools"))]
    pub(in crate::runtime) fn getcpu(&mut self, cpu: u64, node: u64) -> Result<u64> {
        // Linux writes a pair of optional 32-bit integers and ignores the
        // obsolete userspace cache argument. This domain has one NUMA node.
        if cpu != 0 {
            self.vm.write(cpu, &self.local.cpu_id().to_le_bytes())?;
        }
        if node != 0 {
            self.vm.write(node, &0u32.to_le_bytes())?;
        }
        Ok(0)
    }

    fn live_task(&self, id: u64) -> bool {
        id == 0
            || id == self.tid
            || self.tasks.exists(id)
            || self
                .family
                .queue
                .iter()
                .any(|branch| {
                    let scope = branch.identity.scope;
                    self.family.scope().sees(scope)
                        && branch.tasks.exists(scope.local(self.family.scope().candidate(id)))
                })
    }

    pub(in crate::runtime) fn scheduling(
        &mut self,
        call: u64,
        [a, b, c, _, _, _]: [u64; 6],
    ) -> Result<u64> {
        if matches!(call, 140 | 141) {
            let id = u64::from(b as u32);
            let found = match a as i32 {
                0 => self.live_task(id),
                1 => {
                    id == 0
                        || id == self.family.scope().visible(self.family.active.group)
                        || self
                            .family
                            .queue
                            .iter()
                            .any(|branch| {
                                self.family.scope().sees(branch.identity.scope)
                                    && self.family.scope().visible(branch.identity.group) == id
                            })
                }
                2 => id == 0 || self.family.userns().mapped(false) == Some(id as u32),
                _ => return Err(22),
            };
            // Raw getpriority returns 20 - nice. libc converts back to
            // the signed value seen by the application.
            if !found {
                return Err(3);
            }
            if call == 140 {
                return Ok(20);
            }
            // Equal-weight tasks can keep nice zero. Increasing priority
            // is not permitted, and weighted scheduling isn't supported.
            return match c as i32 {
                0 => Ok(0),
                n if n < 0 => Err(13),
                _ => Err(95),
            };
        }

        let id = a as i32;
        if id < 0 || call == 143 && b == 0 {
            return Err(22);
        }
        if !self.live_task(id as u64) {
            return Err(3);
        }
        match call {
            143 => {
                // The x86_64 Linux kernel ABI writes exactly one int.
                self.vm.write(b, &0i32.to_le_bytes())?;
                Ok(0)
            }
            145 => Ok(0),
            204 => {
                let len = b as u32;
                if len < 8 || len % 8 != 0 {
                    return Err(22);
                }
                self.vm.put(c, self.affinity_mask())?;
                Ok(8)
            }
            _ => Err(38),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::context::Registers;

    fn query(m: &mut Machine<'_>, call: u64, a: u64, b: u64, c: u64) -> Result<u64> {
        let mut regs = Registers {
            rax: call,
            ..Default::default()
        };
        m.syscall(&mut regs, [a, b, c, 0, 0, 0])
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn getcpu_uses_optional_checked_int_pointers_and_a_zero_baseline() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, u64::MAX).unwrap();
        assert_eq!(query(&mut m, 309, 0, 0, u64::MAX), Ok(0));
        assert_eq!(query(&mut m, 309, p, 0, 0), Ok(0));
        assert_eq!(m.vm.word(p), Ok(0xffff_ffff_0000_0000));
        assert_eq!(query(&mut m, 309, 0, p + 4, 0), Ok(0));
        assert_eq!(m.vm.word(p), Ok(0));
        assert_eq!(query(&mut m, 309, p + 4093, 0, 0), Err(14));
        m.vm.protect(p, 4096, 1).unwrap();
        assert_eq!(query(&mut m, 309, 0, p, 0), Err(14));
    }

    #[test]
    fn scheduling_uses_guest_task_and_group_lifetimes_only() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let mut regs = Registers::default();
        let thread = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        assert_eq!(query(&mut m, 145, thread, 0, 0), Ok(0));
        for (which, id) in [(0, 0), (0, 1), (0, thread), (1, 1), (2, 1000)] {
            assert_eq!(query(&mut m, 140, which, id, 0), Ok(20));
        }
        assert_eq!(query(&mut m, 140, 3, 0, 0), Err(22));
        assert_eq!(query(&mut m, 141, 0, 0, 0), Ok(0));
        assert_eq!(query(&mut m, 141, 0, thread, u64::MAX), Err(13));
        assert_eq!(query(&mut m, 141, 0, thread, 1), Err(95));
        assert_eq!(query(&mut m, 141, 0, 999, 0), Err(3));
        assert_eq!(query(&mut m, 140, 0, thread, 0), Ok(20));
        for which in 0..3 {
            assert_eq!(query(&mut m, 140, which, 999, 0), Err(3));
        }
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, thread);
        m.exit_thread(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(query(&mut m, 145, thread, 0, 0), Err(3));
        let pid = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(query(&mut m, 145, pid, 0, 0), Ok(0));
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        assert_eq!(query(&mut m, 143, 1, p, 0), Ok(0));
        m.exit = Some(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(query(&mut m, 145, pid, 0, 0), Err(3));
    }

    #[test]
    fn scheduler_checks_target_and_writes_exactly_the_abi_size() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, u64::MAX).unwrap();
        assert_eq!(query(&mut m, 143, 0, 0, 0), Err(22));
        assert_eq!(query(&mut m, 143, 7, p, 0), Err(3));
        assert_eq!(query(&mut m, 145, u64::MAX, 0, 0), Err(22));
        assert_eq!(query(&mut m, 143, 0, p + 4093, 0), Err(14));
        assert_eq!(m.vm.word(p), Ok(u64::MAX));
        assert_eq!(query(&mut m, 143, 0, p, 0), Ok(0));
        assert_eq!(m.vm.word(p), Ok(0xffff_ffff_0000_0000));
        assert_eq!(query(&mut m, 204, 7, 8, p), Err(3));
        for size in [0, 1, 7, 9] {
            assert_eq!(query(&mut m, 204, 1, size, p), Err(22));
        }
        assert_eq!(query(&mut m, 204, 1, 4096, p), Ok(8));
        assert_eq!(m.vm.word(p), Ok(1));
        m.vm.protect(p, 4096, 1).unwrap();
        assert_eq!(query(&mut m, 143, 1, p, 0), Err(14));
        assert_eq!(query(&mut m, 204, 1, 8, p), Err(14));
        assert_eq!(m.vm.word(p), Ok(1));
    }
}
