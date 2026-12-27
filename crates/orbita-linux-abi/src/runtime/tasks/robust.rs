//! Per-thread Linux robust futex lists. The list belongs to user space.
//! Only the exiting thread is inspected, while its siblings are stopped.
use super::pi::{OWNER_DIED, TID, WAITERS};
use super::{Machine, Result};

const HEAD: u64 = 24;
const MAX_NODES: usize = 2048;

impl Machine<'_> {
    pub(in crate::runtime) fn set_robust_list(&mut self, head: u64, len: u64) -> Result<u64> {
        if len != HEAD {
            return Err(22);
        }
        // Linux permits registering a pointer before populating it.
        // Validate the mapping on exit, never retain a kernel reference.
        self.local.robust_head = head;
        Ok(0)
    }

    pub(in crate::runtime) fn get_robust_list(
        &mut self,
        who: i32,
        address: u64,
        length: u64,
    ) -> Result<u64> {
        let head = if who == 0 || who as u64 == self.tid {
            self.local.robust_head
        } else {
            self.tasks
                .pending
                .iter()
                .find(|t| t.tid == who as u64)
                .map(|t| t.local.robust_head)
                .ok_or(3)?
        };
        self.vm.writable(length, 8)?;
        self.vm.writable(address, 8)?;
        self.vm.put(length, HEAD)?;
        self.vm.put(address, head)?;
        Ok(0)
    }

    fn recover_word(&mut self, node: u64, offset: i64, pending: bool) -> Result<()> {
        // Bit zero indicates PI. The regular PI handoff runs first, so
        // a lock already transferred to a waiter is left untouched here.
        let key = (node & !1).checked_add_signed(offset).ok_or(14)?;
        if key & 3 != 0 {
            return Err(22);
        }
        let word = self.u32_at(key)?;
        let owner = word & TID;
        if pending && owner == 0 && node & 1 == 0 {
            self.tasks.wake(key, 1, u32::MAX);
        } else if owner as u64 == self.tid {
            let orphaned = (word & WAITERS) | OWNER_DIED;
            self.vm.write(key, &orphaned.to_le_bytes())?;
            if word & WAITERS != 0 && node & 1 == 0 {
                self.tasks.wake(key, 1, u32::MAX);
            }
        }
        Ok(())
    }

    pub(super) fn release_robust(&mut self) {
        let head = core::mem::take(&mut self.local.robust_head);
        if head == 0 || self.vm.readable(head, HEAD as usize).is_err() {
            return;
        }
        let (Ok(mut node), Ok(offset), Ok(pending)) = (
            self.vm.word(head),
            self.vm.word(head + 8),
            self.vm.word(head + 16),
        ) else {
            return;
        };
        let offset = offset as i64;
        for _ in 0..MAX_NODES {
            let address = node & !1;
            if address == head || address == 0 {
                break;
            }
            // Read next before modifying a user-controlled futex word.
            let Ok(next) = self.vm.word(address) else {
                break;
            };
            if address != pending & !1 && self.recover_word(node, offset, false).is_err() {
                break;
            }
            if next & !1 == address {
                break;
            }
            node = next;
        }
        if pending & !1 != 0 {
            let _ = self.recover_word(pending, offset, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Registers, store::Store};

    #[test]
    fn registration_is_thread_local_and_queries_cover_both_output_words() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(8192, 4096, 3).unwrap();
        assert_eq!(m.set_robust_list(at, 8), Err(22));
        assert_eq!(m.set_robust_list(at, 24), Ok(0));
        let id = m
            .thread(&Registers::default(), [0x10100, at + 8192, 0, 0, 0, 0])
            .unwrap();
        let address = at + 96;
        let size = address + 8;
        assert_eq!(m.get_robust_list(-1, address, size), Err(3));
        assert_eq!(m.get_robust_list(id as i32, address, size), Ok(0));
        assert_eq!(m.vm.word(address), Ok(0));
        assert_eq!(m.vm.word(size), Ok(24));
        m.vm.put(size, 7).unwrap();
        assert_eq!(m.get_robust_list(0, u64::MAX, size), Err(14));
        assert_eq!(m.vm.word(size), Ok(7));
        m.rotate(&mut Registers::default(), true).unwrap();
        assert_eq!(m.tid, id);
        assert_eq!(m.local.robust_head, 0);
        assert_eq!(m.get_robust_list(1, address, size), Ok(0));
        assert_eq!(m.vm.word(address), Ok(at));
        assert_eq!(m.local.child().robust_head, 0);
        assert_eq!(m.local.forked().robust_head, 0);
    }

    #[test]
    fn exit_marks_only_owned_futexes_and_wakes_an_actual_waiter() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let (a, b, c) = (p + 128, p + 256, p + 384);
        for (addr, value) in [
            (p, a + 32),
            (p + 8, (-32i64) as u64),
            (p + 16, c + 32),
            (a + 32, b + 32),
            (b + 32, p),
            (a, 1 | WAITERS as u64),
            (b, 19),
            (c, 1),
        ] {
            m.vm.put(addr, value).unwrap();
        }
        m.set_robust_list(p, HEAD).unwrap();
        let mut regs = Registers::default();
        let id = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.tid, id);
        assert_eq!(m.futex([a, 128, 1 | WAITERS as u64, 0, 0, 0]), Ok(0));
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, 1);
        m.exit_thread(0);
        assert_eq!(m.u32_at(a), Ok(OWNER_DIED | WAITERS));
        assert_eq!(m.u32_at(b), Ok(19));
        assert_eq!(m.u32_at(c), Ok(OWNER_DIED));
        assert_eq!(m.local.robust_head, 0);
        assert!(m.tasks.pending.front().unwrap().wait.is_none());
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.tid, id);
        assert_eq!(regs.rax, 0);
    }

    #[test]
    fn invalid_pointers_cycles_and_offsets_do_not_prevent_thread_exit() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for head in [u64::MAX, p + 4090, 0] {
            m.set_robust_list(head, HEAD).unwrap();
            m.release_robust();
            assert_eq!(m.local.robust_head, 0);
        }
        m.vm.put(p, p + 64).unwrap();
        m.vm.put(p + 64, p + 96).unwrap();
        m.vm.put(p + 96, p + 64).unwrap();
        for offset in [i64::MIN, 3, -8] {
            m.vm.put(p + 8, offset as u64).unwrap();
            m.set_robust_list(p, HEAD).unwrap();
            m.release_robust();
            assert_eq!(m.vm.word(p + 64), Ok(p + 96));
        }
    }
}
